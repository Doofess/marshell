# A per-tab nonce on the shell's own marks, to tell a background ssh from one in front (2026-12-09)

Question (spec #400, for #409 and #411): the owner chose on 2026-12-09 to ask the shell, not Windows, whether an `ssh` is in front. Marshell's scripts put a per-tab random value (a nonce) in their marks. What is the cleanest design, and what does it leave unknown?

Marks: **proven** = run or read on this PC today, or read in the source at the pinned commit. **read** = taken from code or docs and not run. **this PC** = Windows 11 10.0.26300.10075, Windows OpenSSH 10.3p1 (`ssh -V`), Git Bash 5.3.15 (cygwin build), PowerShell 7.7.0 and Windows PowerShell 5.1.26100.10068, WSL 3.0.5.0 with Ubuntu (OpenSSH 10.2p1). **Base** = `current-directory-400` at 18587cdc (also #419's head, `gh pr view 419`).

**Base caveat.** `crates/core/src/ssh.rs` and `crates/core/src/registry/ssh.rs` are **not on the base** (`git ls-tree` finds neither; #409 is in review). I read them in another agent's unmerged worktree (`agent-a5127addbc088dfad`, files dated 2026-12-09 12:37, uncommitted). Every citation to those two files, and to the `Look::ForSsh` parts of `foreground.rs`, is to that work in progress and is marked **(#409 wip)**. `foreground.rs` on the base is 512 lines and has none of it.

## Answer

1. **The nonce is worth doing, and the state it protects is the local shell's command state, not an ssh detector.** Today any `133;A` or `133;D` from any source sets `running = false` (`crates/core/src/pty/session.rs:581-587`; the registry's `CommandState::Prompt`, `registry.rs:1899-1901`). A remote shell's prompt therefore makes the tab look "at its prompt" while the local shell is blocked in `ssh`. That is the whole reason #409 has `Look::ForSsh`, held directory reports and `check_ssh` **(#409 wip: `foreground.rs`, `registry/ssh.rs:1-10`)**. If only marks that carry the tab's nonce may change local state, then `command_running` is the local shell's own truth, and the rule is two lines (section 4).
2. **Carry the nonce in OSC 633, in VS Code's own positional form, not in OSC 133.** `Osc633Strip` removes every 633 from recordings and keeps 133 (`crates/core/src/pty/record.rs:357-445`, proven by its test at `:440-445`). A nonce on a 133 mark would be written to the recording file, and `cat`-ing the tab's own recording in that tab would replay a valid mark. Keep emitting plain 133 for the front end (`src/features/terminal/promptMarks.ts` reads them); the scanner ignores them for state in a tab that has a nonce.
3. **Marks that carry it:** the prompt start, the command start, the command end with its code, the typed line (`633;E`) and the directory (`633;P;Cwd=`). Format in section 3.
4. **Delivery:** an environment variable in the spawn env, read and cleared by the script as its first act (before the user's rc where the shell allows). Not in the process arguments. `ssh` does not forward it, WSL needs one `WSLENV` entry, nested shells do not inherit it. cmd gets no nonce.
5. **What it does not stop:** code running as the same user in the tab can read the shell's initial environment (proven in WSL) or its memory, and can then forge marks. That is the bar VS Code accepts, and the same user can already read `endpoint.json` and drive the app. The nonce defends against a remote shell, a hostile server's output and a file that is `cat`-ed, not against local code execution.
6. **Alternatives:** none is cleaner. `jobs -p` per prompt is a subset (bash, zsh, fish only), `/proc` reading is not reachable from a native process and its tty fields are unproven for a tab, and `GetConsoleProcessList` cannot tell front from back. None is worth combining. The one thing that stays worth keeping from today's code is the `ssh.rs` "does this ssh open a remote shell" test, which the nonce does not replace.
7. **The owner's 2026-12-09 limit** ("an `ssh box &` in Git Bash or zsh may take over the tab") **goes away for tabs that have a nonce**, apart from the shell-builtin case in section 6. It stays for cmd and for a tab whose integration did not load.

## 1. Prior art

### VS Code (`microsoft/vscode`, main at a7f7670e2172cab0964f5159688c931e6d0d455a, read 2026-12-09)

- **Where the nonce comes from (proven, source).** `terminalProcessManager.ts:204`: `this.shellIntegrationNonce = shellIntegrationNonce ?? generateUuid();`, one per process manager, so one per terminal process. It is passed as `nonce:` at `:342` and `:607`.
- **How it reaches the shell (proven).** `src/vs/platform/terminal/node/terminalEnvironment.ts:91-92`: `envMixin['VSCODE_NONCE'] = options.shellIntegration.nonce;`, next to `VSCODE_INJECTION=1`. An environment variable, not an argument.
- **How the shell guards it (proven).**
  - bash, `shellIntegration-bash.sh:219-220`: `__vsc_nonce="$VSCODE_NONCE"` then `unset VSCODE_NONCE`; comment at `:218`: "It's fine this is in the global scope as it getting at it requires access to the shell environment".
  - PowerShell, `shellIntegration.ps1:27-31`: "Store the nonce in a regular variable and unset the environment variable. It's by design that anything that can execute PowerShell code can read the nonce, as it's basically impossible to hide in PowerShell. The most important thing is getting it out of the environment."
- **What it guards (proven, `shellIntegrationAddon.ts`).** `633;E` (`:167`, `:510`: `setCommandLine(commandLine, arg1 === this._nonce)`), `633;P;Cwd=` (`:584-589`: "CWD updates without a matching nonce are treated as untrusted to mitigate spoofing via OSC sequences injected through arbitrary terminal output"), and the `Env*` sequences (`:244-298`, `:527-560`). Untrusted is not dropped: the E line is kept but flagged, and the Cwd is applied as untrusted.
- **What it leaves unguarded (proven).** `633;A`, `B`, `C`, `D`, `F`, `G` carry no nonce in `shellIntegration-bash.sh` (`__vsc_prompt_start` emits `\e]633;A\a`, `:254`, and so on). OSC 7, OSC 9;9 and `OSC 1337;CurrentDir` are "always considered untrusted" (`:684-685`, `:704-705`, `:730-731`). So VS Code does not use the nonce to decide whether a shell is at its prompt, which is the question here. It uses it to decide whether to *trust* a command line and a folder.
- **Git history (proven, `gh api commits`).** `e738d82dd` 2023-05-04 "Use a nonce to verify si commands"; `0a9a53fa8` the same day "Allow both trusted and untrusted commands"; `dffb61695` 2023-05-09 "Set SI command line when nonce is not passed"; `82a820a45` 2026-05-18 "Terminal: validate nonce on shell integration CWD updates (#316474)".
- **A Windows 10 exception (proven, `shellIntegration.ps1:47`, `:134`, `:230-231`).** `IsWindows10 = $IsWindows -and Major -eq 10 -and Build -lt 22000`; on it the script does not send the nonce with `E` or `P;Cwd` ("as it seems to echo to the terminal sometimes"). The reason is a ConPTY echo on Windows 10 builds below 22000. **Not probed here** (this PC is build 26300). It may apply to a Marshell user on Windows 10, so section 6 asks for a check on one before this ships.
- **A remote VS Code shell gives Marshell no prompt signal (proven).** `shellIntegration-bash.sh` and `shellIntegration.ps1` contain no `]133` (grep finds none); they emit 633 only, which `Osc133Scanner` ignores for A, B, C and D. But its `633;E;<line>;<vscode nonce>` is parsed today as a typed line: `START_LINE` hands the whole body, nonce included, to `unescape` (`crates/core/src/pty/osc133.rs:48`, `:226`). With a tab nonce that mark is rejected (its value is VS Code's, not ours). That closes a small hole that exists now (a remote VS Code shell sets the tab's shown command line).

### Windows Terminal (`microsoft/terminal`, main at c6e40e9248256ec3bdf6e81e7c55fe9e3ad6c63e, read 2026-12-09)

- **OSC 133 (proven, `src/terminal/adapter/adaptDispatch.cpp:3704-3772`).** `DoFinalTermAction` splits on `;`, reads only the first part as the action letter (`A`, `B`, `C`, `D`) and `parts[1]` of `D` as the exit code. Extra parts after the letter are ignored, so a `;<param>` on `A` is harmless there. All of it is behind `Feature_ScrollbarMarks`. There is **no nonce, no trust notion and no remote handling**; a comment says the rest of FTCS is tracked in GH#11000. Not an equivalent.
- A parameter on `D` is read as the exit code: `D;;x` would be parsed as an error code (`:3745-3758`). Another reason to keep nonces out of 133.

### Others

- **iTerm2** (documented, https://iterm2.com/documentation-escape-codes.html): `OSC 1337;RemoteHost=user@host` and `CurrentDir=` report the *machine* and folder, so the terminal knows which host a prompt is from. No secret; it trusts the shell. Marshell's host check on OSC 7 (`osc133.rs:455-470`) is this idea.
- **kitty** (documented, https://sw.kovidgoyal.net/kitty/kittens/ssh/): the `ssh` kitten has ssh run a bootstrap script that installs kitty's shell integration on the remote, and gates the transfer with "a random one-time password" kept in local shared memory. That is a nonce for the *bootstrap*, not for marks. The page does not describe telling a remote prompt from a local one. The shell-integration page (first 100000 characters) has the `KITTY_SHELL_INTEGRATION` variable and no remote/local distinction in what I read; its SSH section was not read.
- **Not found:** any terminal that authenticates prompt marks with a per-tab secret to tell remote from local. I searched VS Code (source), Windows Terminal (source), iTerm2, kitty (docs); I did not read WezTerm, Ghostty or Alacritty/foot source.
- **Marshell's own precedent (proven, `crates/core/src/pty/osc133.rs:43`, `crates/core/src/server/sessions.rs:721-739`).** The harness end mark `633;P;MarshellEnd=<secret>` carries a per-launch secret that the session compares (`end_secret.as_deref() == Some(secret)`). The nonce is the same device used for every prompt. The secret goes in the argv of the launch line (hex, `detect.rs:1043`), which is weaker than an environment variable (see section 2).

## 2. Delivery

The name is `MARSHELL_NONCE` (through `brand::env_var("NONCE")`, as `TAB_ID` is, `sessions.rs:708-716`). It must not start with `LC_` or equal `LANG`, `COLORTERM`, `NO_COLOR`: this PC's Ubuntu client has `SendEnv LANG LC_* COLORTERM NO_COLOR` (proven: `/etc/ssh/ssh_config:50` in the distro).

One nonce per `Session::spawn`, so per process generation, from the OS random source, 128 bits as 32 hex characters, kept in the session and compared there (the same lifetime as `end_secret`). A restarted tab gets a new one.

| Shell | How it gets in | Read and cleared | Notes |
|---|---|---|---|
| PowerShell 7 | `Applied.env` (`shell.rs:44-48`, set after the profile's env) | `marshell.ps1` reads `$env:MARSHELL_NONCE` into a global and sets `$env:MARSHELL_NONCE = $null`. **Proven**: after that a `cmd /c echo` child sees nothing, in 7.7.0 and in 5.1.26100.10068 | The script runs after `$PROFILE` (`marshell.ps1:2`), so the profile and anything it starts can see the variable. Same for VS Code. Any code in the session can read the global (VS Code's own comment, above). |
| Windows PowerShell 5.1 | same | same | Same script; no `` `e `` escape, the script already uses `[char]27` |
| Git Bash | `Applied.env` | first lines of `marshell.bash`, **before** it sources the user's rc: `__marshell_nonce=$MARSHELL_NONCE; unset MARSHELL_NONCE` | `unset` removing it from children is **proven** in the same bash 5.3.15 build (`X=... bash -c 'unset X; bash -c "echo ${X-unset}"'` printed `unset`). `/proc/$$/environ` printed no `X=` line (proven, this PC). |
| WSL bash | `Applied.env` **plus** `WSLENV` | same | See below |
| zsh | `Applied.env` | the `zsh/.zshenv` shim, at its top, before it sources the user's `.zshenv` | read, not run (no zsh here) |
| fish | `Applied.env` | `-C 'source …'` runs after `config.fish` (fish docs), so the user's config sees it | read |
| cmd | not carried | n/a | below |

- **Environment, not a script argument (proven reasoning from `proctree.rs:192-213`).** Marshell reads a process's command line with `PROCESS_QUERY_LIMITED_INFORMATION`, the weakest right there is; any same-user process can do that. Reading an environment block needs `PROCESS_VM_READ` as well. The argv route also puts the value in `wsl.exe`'s command line in the WSL case. The argv route is what `line_argv_with_end` does for the harness secret today; it is acceptable there because that secret ends only a launch row.
- **Does `ssh` forward it? No (proven on this PC, documented).** Windows OpenSSH 10.3p1: `ssh -G -F NUL box` printed no `sendenv` line. Git's `etc/ssh/ssh_config`: no `SendEnv` or `SetEnv` (searched with Grep). WSL Ubuntu client: `SendEnv LANG LC_* COLORTERM NO_COLOR` (so avoid those names). Documented, https://man.openbsd.org/ssh_config: "The default is not to send any environment variables" (except `TERM`); https://man.openbsd.org/sshd_config `AcceptEnv`: "The default is not to accept any environment variables". The server needs `AcceptEnv` too; I did not find the Debian or Ubuntu `sshd_config` text (no sshd in this distro: `/etc/ssh/sshd_config` absent). And because the script clears the variable, a person's `SendEnv *` sends nothing of it.
- **WSL (proven).** With `WSLENV` empty, `wsl.exe -e sh -c 'echo ${MARSHELL_NONCE_PROBE-unset}'` printed `unset`; with `WSLENV=MARSHELL_NONCE_PROBE` it printed the value. So Marshell must add `MARSHELL_NONCE` to the spawn env's `WSLENV` (appending `:MARSHELL_NONCE` to the person's own value, not replacing it). The dispatcher (`shell.rs:145-162`) then `exec`s the shell and the shell script clears it. The WSL probe also showed `unset` in bash hides it from a grandchild but **not from `/proc/<pid>/environ`**: after `unset`, `tr '\0' '\n' </proc/$$/environ` still listed the variable (proven). So a program in a WSL tab can read it from its parent's `environ`. To avoid that the dispatcher would have to hand the value over some other way (a one-shot file); I do not recommend it (section 6).
- **Nested local shells (proven by the clear).** They do not inherit it: it is out of the environment. So a nested bash inside a tab has no nonce, even if it loads the same script by hand. **That is right**: a nested shell is a program the tab's shell is running; its prompt is not the tab's. Under the rule the tab stays `Running` while it sits at its own prompt, and #411 will not type into it.
- **A harness or child program.** It cannot read the variable from its own environment (cleared before it starts). Any same-user process can read the shell's initial environment on Linux (proven), and the process memory on both systems (read). Threat model: this nonce is not a defence against local code running as the user. That code can already read `endpoint.json` and call the API (`docs/research/2026-12-08-marshell-input-toggle.md`, threat model). What it defends is: bytes on the terminal that did not come from the local shell, which is what a remote shell, a server's banner, a `cat`-ed file and a log replay are.
- **cmd.** There is no script and no variable to read: the only hook is `PROMPT`, which `cmd_prompt` builds into the spawn env (`shell.rs:136-143`). `PROMPT` could hold the nonce, but every child inherits `PROMPT` and `set` prints it, so it can be read by every process and by the person's own `set`. It would still beat a remote shell (not forwarded by default). The simpler answer: **cmd tabs get no nonce and keep today's rules** (#409's process chain and held reports, **(#409 wip)**). cmd has no `&` background of a console program either, and no Ctrl+Z.

## 3. The marks

All in OSC 633, in VS Code's positional form (the nonce last), terminated by ST as the scripts do now. Scripts with no `MARSHELL_NONCE` (run outside a tab) keep emitting today's plain 133.

| Meaning | Today | With a nonce (new) |
|---|---|---|
| prompt start | `133;A` | `633;A;<nonce>` |
| command start | `133;C` | `633;C;<nonce>` |
| command end | `133;D` or `133;D;<code>` | `633;D;<code>;<nonce>` (code may be empty) |
| typed line | `633;E;<escaped>` | `633;E;<escaped>;<nonce>` (VS Code's exact form, `shellIntegrationAddon.ts:167`) |
| directory | `7;file://<host>/<path>` | `633;P;Cwd=<percent-encoded path>;<nonce>` |

- **Keep emitting the 133 marks and OSC 7 too.** The front end uses 133 (`src/features/terminal/promptMarks.ts`, `TerminalView.tsx`), other terminals use 133 and 7, and tests read them. The scanner, built with the tab's nonce, takes state only from the attested 633 forms and drops 133 A/C/D, OSC 7 and OSC 9;9 for state and cwd in that tab.
- **One printf per mark is added** (a builtin in bash, zsh, fish; one `[Console]::Write` in PowerShell, already used). No new fork. The existing comment in `marshell.bash:39` says a command substitution would fork in Git Bash; none is added.
- **Where the nonce is baked.** bash: `PS1` and `PS0` hold the literal (`marshell.bash:31`, `:77`); zsh `PS1` (`marshell.zsh:47`). These are shell variables, not exported by default, but visible to `echo $PS1` in the same shell. PowerShell reads the global.
- **Required script change: the "already marked" guards must look for the attested form.** `marshell.bash:75-77` and `marshell.zsh:46-47` skip adding the prompt mark when `PS1` already contains `133;A`. A user's own `133;A` (oh-my-posh with `shell_integration`, the Windows Terminal tutorial snippet) would suppress ours and the tab would stay `Running` forever. They must test for `633;A;<nonce>`. `marshell.ps1`'s `__MarshellInstallPrompt` and its `PSConsoleHostReadLine` re-mark path (`:48-58`) already add the mark when a theme replaced `prompt`; they need only the new form.
- **Strict parsing.** `Osc133Scanner` is built with the nonce (`Option<String>`), at the place the session makes its scanner. In a tab with a nonce:
  - a `633;A|C|D|E|P;Cwd` whose last field is missing or is not the nonce is **dropped**: no mark, no state change (a count is kept for a diagnostic only);
  - a 133 A/C/D is **ignored for state** (still reaches xterm.js);
  - OSC 7 and 9;9 are not the tab's directory; a *different host* still produces `Mark::Remote`, as `cwd_from_osc7` does now, for the `ssh` row's remote part (the owner's ruling 2 of 2026-12-09 says a remote path never applies anyway);
  - `633;E` with a wrong nonce is dropped, which also closes the VS Code case above.
  - Scanner, not callback: the mark enum (`Mark::PromptStart`, `Executed`, `Finished`, `CommandLine`, `Cwd`) then needs no change, and the registry's match arms (`registry.rs:1899-1915`) stay as they are. The other way (the scanner returns the raw value and the callback compares, as `sessions.rs:737-739` does for `HarnessEnd`) puts a field on five variants and on every match. I read both; the scanner is cheaper.
- **Should OSC 7 and 9;9 carry it?** Not in their own form: OSC 7 is a URI that other readers parse and 9;9 is a bare path; adding a field breaks them. The attested `633;P;Cwd=` replaces them for state, as above. A local `cd` then reaches Marshell only through it, and a remote or local-looking OSC 7 never moves the tab. That removes #409's held-report logic **(#409 wip: `registry/ssh.rs` `Held`, `place_before`, `MAX_HELD`)** for a tab with a nonce.

## 4. The rule

State of the local shell, per spawn, from attested marks only: `Unknown` (none yet), `Prompt` (last was `A`, no `C` since), `Run` (last was `C`, no `A` since). `D` carries the exit code.

**An `ssh` is in front when an interactive `ssh` is alive (as `ssh.rs` decides: it opens a remote shell, `ssh.rs:128`, `:174` of #409 wip) and the local shell is `Run` or `Unknown`. It leaves the front when the local shell is `Prompt`, or the `ssh` is gone.** A remote prompt can never put the shell in `Prompt`, because it cannot carry the nonce.

At `Prompt` the watcher does not need to read for an `ssh` at all: today's `at_prompt` shortcut (`foreground.rs:203-210`) becomes correct again, and #409's `Look::ForSsh` and `check_ssh` **(#409 wip)** are needed only for tabs with no nonce.

| Case | Local attested marks | `ssh` alive | Result | Why |
|---|---|---|---|---|
| `ssh box` | `C` | yes | in front | `Run` plus a remote-shell ssh |
| remote prompts, MOTD, a remote shell with Marshell's script | none attested | yes | still in front | unattested, ignored; the remote script has no nonce so it emits plain 133 |
| remote shell with VS Code's integration | none (VS Code's `633;A` carries no nonce; its `E` carries VS Code's) | yes | still in front | dropped |
| `ssh box &` (bash, zsh, fish) | `C` then `D`, `A` | yes | **not in front** | the local shell is at `Prompt` |
| Ctrl+Z, then `bg` | `D`, `A` after the stop; `bg` gives `C`, `D`, `A` | yes | not in front | `Prompt` |
| `fg` | `C` | yes | **in front again** | the local `fg` command is `Run` |
| `ssh -f box cmd` | ssh in front while it authenticates, then `D`, `A` | the forked ssh, if found | not in front after the fork | `Prompt` |
| ControlPersist master | `D`, `A` after the master forks | master alive | not in front | `Prompt` |
| `ssh box` through a live master | `C` | the mux client | in front | `Run` |
| `git pull`, `git push`, `scp` over ssh | `C` | an ssh with a remote command | **not a remote shell** | not interactive (`ssh.rs:128`; `only_an_ssh_that_opens_a_remote_shell_is_interactive`, `ssh.rs:393`); no nonce involved |
| nested local shell (`bash` inside PowerShell) | `C` only | no | `Run` | its marks, if any, have no nonce |
| nested local shell, then `ssh` in it | `C` only | yes | in front | the outer shell stays `Run` |
| oh-my-posh / starship replacing the prompt | the script re-marks (see section 3) | whatever | as above | needs the "attested form" guard |
| a theme that emits its own 133 | its marks have no nonce | whatever | ignored | ours still arrives |
| tab before its first prompt | none | yes | in front | `Unknown` counts as `Run`: a shell blocked in `ssh` has not prompted |
| tab whose program is `ssh` (profile command) | no shell, no integration | yes | in front | no nonce; #409's ruling A |
| cmd tab | no nonce | yes | today's rules | **(#409 wip)** |
| WSL tab: `ssh box` inside the distro | `C`, with the attested `E;<line>` | not visible from Windows | in front | the attested typed line is the only source; see below |
| `ssh box &` in PowerShell 7 | `C`, `D`, `A` | grandchild of a job host | not in front | `Prompt`; PS7 `&` runs a job in another process |

- **WSL.** Windows sees `wsl.exe`, not the distro's `ssh`, so #409 reads the command line there **(#409 wip: "WSL's ssh is read from its command line only", `ssh.rs:216`)**. With a nonce that line is the attested `633;E`, so a remote shell cannot set it. Not proven in a WSL tab (no live test run).
- **A local program that exits while ssh is in front** gives `D`, `A` and ends the front as it should.

## 5. Alternatives

- **Prompt hook reporting `jobs -p` at each prompt.** Read, with one probe. It covers bash, zsh and fish only; PowerShell's `Get-Job` does not list a native background `ssh`. `jobs -p` in bash prints pids; Marshell would then need the Windows pid of each (`/proc/<pid>/winpid`, proven below). A report is stale as soon as `fg` runs (there is no prompt then), and `ssh -f` and a ControlPersist master are not jobs at all. In Git Bash, command substitution forks and the scripts already avoid it. It is a subset of the nonce rule: at `Prompt`, "a background job exists" says nothing about whether one is in front. Not worth combining.
- **MSYS `/proc/<pid>/stat` and `winpid`.** Probed on this PC (non-tty, `bash -c 'set -m; sleep 40 &'`): the child's `pgrp` differed from the shell's (child 1937, shell 1897) and `/proc/<pid>/winpid` mapped to Windows pids (self 28604, child 38508). That is **all** it proves. `tty_nr` was 0 and `tpgid` -1 because there was no tty, so nothing was shown about a tab's foreground group. It only describes MSYS processes (Git's `ssh.exe`, `sleep`), not Windows OpenSSH, and a native Marshell process cannot read cygwin's shared tables without running `ps` or `cat /proc` through Git's bash once a second. Not cleaner; not worth combining.
- **`AttachConsole` plus `GetConsoleProcessList` in a helper.** Documented (https://learn.microsoft.com/en-us/windows/console/getconsoleprocesslist, `attachconsole`): it lists the processes attached to the console and takes no side, and "A process can be attached to at most one console", so a helper process is needed. A foreground and a background `ssh` share the console, so the list cannot tell them apart. It can find an `ssh -f` that lost its parent (the chain walk by parent pid, `proctree.rs:167-186`, would miss it), which the nonce rule does not need. The page also says the API "is not recommended" and "does not have a virtual terminal equivalent". Not worth combining.

## 6. Recommendation, files, tests, limits

**Design.** Per-tab nonce in the spawn env; the script reads and clears it first; attested 633 marks for state (A, C, D, E, Cwd); the scanner built with the nonce drops anything else for state; `command_running` then means the local shell; `ssh in front = interactive ssh alive and not Prompt`.

**Files it would change** (all on the base except the two marked):
- `crates/core/shell/marshell.{ps1,bash,zsh,fish}` and `zsh/.zshenv`: read and clear; the attested forms; the "already marked" guards in bash and zsh.
- `crates/core/src/shell.rs`: make the nonce, `build()` puts `MARSHELL_NONCE` in `Applied.env`, the WSL dispatcher path adds `WSLENV`; `describe()` unchanged.
- `crates/core/src/pty/osc133.rs`: `Osc133Scanner::with_nonce`, the 633 `A|C|D` forms, `E` and `P;Cwd` check (parser at `:306-326`, finish at `:221-250`).
- `crates/core/src/pty/session.rs` (scanner made there; nonce kept for the spawn) and `crates/core/src/server/sessions.rs:708-760` (generate beside `end_secret`).
- `crates/core/src/server/foreground.rs`: the rule; `at_prompt` (`:203`) is trusted again for a tab with a nonce.
- **(#409 wip)** `crates/core/src/ssh.rs`, `registry/ssh.rs`: held reports, `Look::ForSsh` and `check_ssh` go for tabs with a nonce; they stay for cmd and legacy.
- #411: the input gate allows only `Prompt`, and (belt) no interactive `ssh` alive. Strictly the nonce alone makes a remote prompt impossible, but a native `ssh.exe` in the background shares the console's input and Windows has no job control to stop it (read; not probed), so refuse while one is alive until a live test says otherwise.

**Test seam.** `crates/core/tests/shell_integration.rs` starts real shells through `shell::integrate` and reads their `Mark`s through the session (`Shell::start_with`, `:48-90`). Add: the integration env carries the nonce and the shell's own marks are accepted; a stand-in line that prints a plain `\x1b]133;A\x07`, a wrong-nonce `633;A;deadbeef`, and a remote-style `633;E;x;<wrong>` produces **no** mark; `env` in the shell no longer lists `MARSHELL_NONCE`; the rc that prints its own 133 does not suppress ours. A scanner unit test per mark with the right, wrong and missing nonce (beside `osc133.rs:983-1030`). For the rule itself a fake `ssh` (a shell function or a script that prints a remote-looking prompt with plain 133 and `sleep`s) in the stand-in shell: front while it runs in the foreground, `&`, Ctrl+Z, `bg`, `fg`. The Ctrl+Z and `fg` cases need a live Git Bash in a ConPTY and are **not proven on this PC** (I ran no ConPTY job-control test).

**Known limits.**
- Local code running as the user can forge marks (section 2).
- **A shell builtin or function that keeps the local shell `Run` while only a background `ssh` is alive** (`ssh box &` then `while true; do :; done`): the process chain follows the newest child, so the background `ssh` can be the chain, and the rule reads in front. Narrow.
- A tab whose integration did not load, cmd tabs, and a profile whose command is `ssh`: today's rules.
- WSL: a program can read the nonce from `/proc/<ppid>/environ` (proven). A one-shot file would hide it and adds file lifecycle; not recommended now.
- The Windows 10 builds before 22000 may echo long OSC 633 with the nonce (VS Code's exception, above). Needs a check on one before shipping; the fallback is VS Code's: no nonce on those builds, so those tabs use today's rules.
- Native `ssh.exe` in the background shares the console's input (read).
- Strict mode has a cost: after a `C` that is never followed by an attested `A` (the user's rc `exec`s another shell, or the script's marks are lost), the tab stays `Running`. It is the same as a tab that never had integration.
- A bash PS1 holds the nonce as text; `echo $PS1` in the same shell shows it.

## What changes in earlier notes

- `2026-12-08-ssh-tabs.md` says the prompt marks of a remote shell reach the tab and cannot be told apart (the #409 workaround rests on it). With a nonce they can, for a tab that has one. Its finding that the foreground chain names the first `ssh` still stands and is still what finds the process.
- `2026-12-08-shell-current-folder.md` section 4 ("kitty re-reports at each prompt and uses a custom scheme so an ssh kitten can tell remote from local") stays right for other terminals; Marshell's own answer here is the attested `633;P;Cwd=`.
- The owner's 2026-12-09 limit ("an `ssh box &` run in the background in Git Bash or zsh ... may still take over the tab") is replaced by the shell-builtin limit above, for tabs with a nonce.

## Not found, not probed

- No zsh, no fish on this PC: their scripts were read, not run.
- No live ConPTY run of Ctrl+Z, `bg`, `fg` with Git's `ssh.exe`, or of a native `ssh.exe` with `&`.
- Win32-OpenSSH support for `-f` and `ControlMaster`: not looked up, not probed (I did not connect to anything). The rule does not depend on it.
- The Debian or Ubuntu `sshd_config` `AcceptEnv` default text (no sshd here).
- The Windows 10 echo behaviour.
- A stray folder: I copied upstream sources (VS Code and Windows Terminal files fetched with `gh api`) to `C:\Users\Home Office\AppData\Local\Temp\scoutnonce\`, which is not the sanctioned scratch folder. Nothing there is in a git repo; the probe scripts ran inline and wrote nothing to `scratchpad\scout-nonce\`.
