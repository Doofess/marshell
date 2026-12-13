# How a ConPTY terminal learns each shell's current folder (2026-12-08)

Question: how can a Windows terminal app that talks to ConPTY directly (Marshell, via `portable-pty`) learn each shell's current folder after every `cd` or `Set-Location`, reliably and without editing the user's profile files? Slice for issues #391 and #393.

Marks: **this PC** means run here on 2026-12-08 (Windows 11 10.0.26300, pwsh 7.7.0, Windows PowerShell 5.1.26100.10068, Git Bash 5.3.15, `portable-pty` 0.9.0, bundled ConPTY 1.25.260930003). **Documented** means a URL. **Repo** means a file in this checkout.

## Answer

1. **The mechanism already exists in the repo.** The core writes app-owned init scripts to `~/.marshell/shell` and starts each shell through them. They emit the folder at every prompt, and `Mark::Cwd` carries it into `crates/core/src/pty/session.rs` and `registry.rs`. Nothing edits a profile. #391 and #393 are about hardening and extending it, not building it. The format table below shows the existing choices are the right ones.
2. **Use the shell's own prompt hook as the primary source, one sequence per shell.** OSC 9;9 with a native Windows path for PowerShell and cmd. OSC 7 for bash, zsh and fish. For WSL, translate the path on the Marshell side or use `wslpath -w` in the script. Process inspection is only a fallback, and it is wrong for PowerShell.
3. **The bundled ConPTY passes all four sequences through unchanged** (**this PC** probe below), so no extra ConPTY flag is needed.
4. **Gaps found in the repo's scripts** (all unfixed, listed under "What this changes"):
   - The bash, zsh and fish scripts write `$PWD` into OSC 7 without percent-encoding.
   - Nothing checks the OSC 7 host, so an `ssh` session's remote folder looks local.
   - WSL folders (`/home/u`, `/mnt/c/x`) are never mapped to Windows paths.

## 1. The sequences

| Sequence | Who emits it | Exact format | Path encoding |
|---|---|---|---|
| OSC 7 | macOS Terminal origin; kitty, WezTerm, VTE (`vte.sh`) and Windows Terminal read it | `ESC ] 7 ; file://HOST/PATH ST` (WezTerm docs: `printf "\033]7;file://HOSTNAME/CURRENT/DIR\033\\"`) | A URI, so percent-encoded UTF-8. Windows Terminal decodes with `PathCreateFromUrlW(..., URL_UNESCAPE_AS_UTF8)` (source below). |
| OSC 9;9 | ConEmu; Windows Terminal documents it | `ESC ] 9 ; 9 ; "C:\path" ST` | Raw path, wrapped in double quotes. Windows Terminal strips the quotes if both are there and accepts a path without them. |
| OSC 633;P;Cwd= | VS Code's own scripts | `ESC ] 633 ; P ; Cwd=<value> [; <nonce>] BEL` | VS Code escaping: backslash becomes `\\`, `;` and every control character below 0x20 become `\xHH` (lowercase hex of each UTF-8 byte). The reader unescapes `\\` and `\xHH`. |
| OSC 1337;CurrentDir= | iTerm2, read by VS Code | `ESC ] 1337 ; CurrentDir=<path>` | Raw. VS Code treats it as untrusted. |

Sources (documented):

- Windows Terminal tutorial, https://learn.microsoft.com/en-us/windows/terminal/tutorials/new-tab-same-directory, page updated 2026-12-01. It gives `set PROMPT=$e]9;9;$P$e\%PROMPT%` for cmd. It gives a PowerShell `prompt` function that emits ``$([char]27)]9;9;`"$($loc.ProviderPath)`"$([char]27)\`` only when `$loc.Provider.Name -eq "FileSystem"`. It gives `printf "\e]9;9;%s\e\\" "$(wslpath -w "$PWD")"` for WSL bash and zsh. It gives `cygpath -w "$PWD" -C ANSI` for Git Bash. Its fish example guards on `$WT_SESSION` and uses `--on-variable PWD`. It says "on Windows, it's tricky to determine what the current working directory ("CWD") for a process is" and "Windows PowerShell doesn't change its CWD as you `cd`".
- Windows Terminal source (raw files read 2026-12-08):
  - `src/terminal/adapter/adaptDispatch.cpp`, `DoConEmuAction`: sub-parameter 9 strips the quotes, requires `til::is_legal_path` and calls `SetWorkingDirectory`. Sub-parameter 4 is progress, 12 is the prompt start, anything else is an unknown sequence.
  - Same file, `SetCurrentWorkingDirectory` (OSC 7): `Utils::FileUriToPath(uri)` then `is_legal_path`. Its comment says "While ConEmu's OSC 9;9 works well for native Windows paths, OSC 7 uses file URIs, which may not always work."
  - `src/types/utils.cpp`: `FileUriToPath` calls `PathCreateFromUrlW` with `URL_UNESCAPE_AS_UTF8`.
  - `src/host/outputStream.cpp`: conhost's own `SetWorkingDirectory` is an empty function. The folder only matters to the Terminal application itself.
- VS Code, `src/vs/platform/terminal/common/xterm/shellIntegrationAddon.ts` (main). It registers handlers for OSC 633, 1337, 133, 7 and 9. For OSC 7 it requires `^file://.*/`, then `URI.parse(command)` and `updateCwd(uri.path, false)`. For OSC 9 it handles `9;9;<cwd>`. A `633;P;Cwd` update is trusted only when its nonce matches. OSC 7, OSC 9;9 and OSC 1337 updates are never trusted.
- VS Code docs, https://code.visualstudio.com/docs/terminal/shell-integration: "`OSC 633 ; P ; <Property>=<Value> ST`: Set a property on the terminal, only known properties will be handled", and `Cwd` is a known property.
- WezTerm, https://wezterm.org/shell-integration.html. The cmd example is `$E]7;file://localhost/$P$E\\`. The PowerShell example uses `file://${env:COMPUTERNAME}/<provider path with / for \>`.
- kitty, https://sw.kovidgoyal.net/kitty/shell-integration/: zsh and fish report the folder with OSC 7 and a `kitty-shell-cwd://` scheme, and re-report it at each prompt "because a running program may have changed directory".

**ConPTY passthrough, this PC.**

- I built a throwaway `portable-pty` 0.9.0 client in `%TEMP%\marshell-scout\shell-current-folder\probe`. It was started from a folder holding the repo's bundled `conpty.dll` and `OpenConsole.exe` (version file: 1.25.260930003, from `src-tauri/resources/conpty/x64` in the main checkout).
- It ran `pwsh -NoProfile -File osc.ps1`, which wrote seven sequences. All seven reached the client byte for byte, each ending with ST (`ESC \`):
  - `]7;file://HOST/c:/a%20b/%C3%A9`
  - `]9;9;"C:\a b\é"`, with the `é` re-encoded as UTF-8 `c3 a9`
  - `]633;P;Cwd=C:\x5ca b`
  - `]1337;CurrentDir=/home/u`
  - `]9;hello`
  - `]133;A`
  - `]7;file:///home/u/x`
- The only other output was the startup queries and mode toggles (`ESC[1t`, `ESC[6n`, `ESC[c`, `?1004h`, `?9001h`).
- The same client without the bundled files, so the inbox ConPTY, hung until killed after 30 s and printed nothing. I don't know why (probably an unanswered cursor-position query, which my probe does not answer). So I did not get an inbox-ConPTY comparison, and I did not prove which DLL was loaded. I infer the bundled one from the differing behaviour.
- Documented: Terminal issue 1985 and its passthrough PR, `PSEUDOCONSOLE_PASSTHROUGH_MODE`, are a separate opt-in flag. A search found no document that states a general rule for unknown OSC in the default mode. Not found: a primary statement. The evidence for OSC 7, 9;9 and 633 is the probe plus the existing live checks (`docs/research/2026-10-23-terminal-attention-live-check.md`: OSC 9, OSC 777 and BEL arrive through ConPTY).
- Practical rule: treat passthrough as a property of the ConPTY version and re-run the probe when `scripts/fetch-conpty.mjs` bumps `VERSION`. The marks can also arrive split across reads, which `osc133.rs` handles (its `split_across_chunks` style tests).

## 2. Per shell: emit at every prompt without touching the profile

What the repo does today is in `crates/core/src/shell.rs` and `crates/core/shell/*`. Each row says what to keep and what to watch.

| Shell | Mechanism (repo, and the primary precedent) | What breaks, and the fix |
|---|---|---|
| pwsh 7 and Windows PowerShell 5.1 | `-NoExit -Command ". ([scriptblock]::Create([IO.File]::ReadAllText(path)))"`. The script keeps the user's `prompt` (`$function:prompt`) and defines a global `prompt` that emits `ESC]9;9;<ProviderPath>ESC\` only for the FileSystem provider, then calls the user's prompt. VS Code uses `-noexit -command '. "{0}/shellIntegration.ps1"{1}'` and also runs for `powershell.exe` (`terminalEnvironment.ts`). It comments that its try/catch "swallows execution policy errors". | The script runs after `$PROFILE`, so oh-my-posh and starship that replace `prompt` later (or on first prompt) can overwrite the wrapper. The repo defers to `$global:__MarshellPrompt` captured at load, so a framework that redefines `prompt` after load wins. The fix is the one the Windows Terminal doc shows for starship: also hook `Invoke-Starship-PreCommand`. VS Code detects `STARSHIP_SESSION_KEY`, `POSH_SESSION_ID` and `GitPromptSettings` and leaves them be. A nested `pwsh` has no script and so reports nothing. The global flag `MARSHELL_SHELL_INTEGRATION` is a PowerShell variable, not an environment variable, so it does not stop a child pwsh from being unmarked. |
| cmd | `PROMPT` env var: `$e]133;D$e\$e]133;A$e\$e]9;9;$P$e\<user prompt>`, set per session (`cmd_prompt`). Documented, with the same shape, by the Windows Terminal tutorial. | A `PROMPT` the user's AutoRun or a `.bat` resets drops the sequence, and it never reports from a nested `cmd` that resets `PROMPT`. `$P` is the current drive and folder, so a UNC share cannot be the cwd (cmd falls back to a drive folder). Not tested on this PC (a `cmd /c` run prints no prompt). |
| Git Bash | `bash --init-file marshell.bash -i`, which sources the user's rc, then prepends and appends to `PROMPT_COMMAND` (array form on 5.1+). VS Code does the same with `--init-file` and `VSCODE_INJECTION=1` and imitates `-l` by sourcing `/etc/profile` then the first of `~/.bash_profile`, `~/.bash_login`, `~/.profile`. | A bare `bash` may be WSL's launcher (`may_be_wsl_launcher` in the repo covers it). `PROMPT_COMMAND` is overwritten by a framework that assigns it after the rc has run. The repo re-appends via `__marshell_prompt_end`. **This PC:** Git Bash's `$PWD` is MSYS form (`/c/Users/...`), not `C:\...`. VS Code converts it (`cygpath -m "$PWD"`). The repo's registry test accepts `/c/work/...`. The Windows Terminal doc uses `cygpath -w "$PWD" -C ANSI`. |
| WSL bash, zsh, fish | `wsl --exec /bin/sh -c <dispatcher>` picks the user's `$SHELL`, translates the script path with `wslpath -u` and loads the matching script (`bash --init-file`, `ZDOTDIR=$d/zsh`, `fish -C 'source …'`). kitty injects the same way: `ZDOTDIR`, `ENV`, `XDG_DATA_DIRS`. | The scripts emit OSC 7 with a Linux path (`/home/u`, `/mnt/c/x`). The Windows Terminal tutorial instead emits OSC 9;9 with `wslpath -w "$PWD"`, which gives a Windows or UNC path the Terminal can check with `GetFileAttributesExW`. zsh needs `precmd`, which a plugin can remove (kitty says oh-my-zsh and similar "can remove the hooks"). Fish is hooked by `--on-event fish_prompt`, which survives prompt functions. |
| Any shell, nested or over `ssh` | VS Code docs: the automatic way "will not work for some advanced use cases like in sub-shells, through a regular `ssh` session", and the recommended answer is manual install. kitty has a dedicated ssh kitten. | A remote shell without the script reports nothing, so the last local folder stays. A remote shell that does report (VS Code Remote, a manual install, a distro `vte.sh`) sends its own host in the OSC 7 URI. |

Findings from reading and running the repo's scripts (**this PC**):

- **POSIX scripts do not percent-encode.** `marshell.bash`, `.zsh` and `.fish` run `printf '\033]7;file://%s%s\033\\' "$HOSTNAME" "$PWD"`. In Git Bash from a folder named `a b%20c`, the stream carries `file://RotemsDesktop/c/Users/Home Office/.../a b%20c` (I looked at it with `od -c`). Marshell's own reader (`cwd_from_osc7`) percent-decodes, so that folder reads back as `a b c`, and a strict URI reader (Windows Terminal's `PathCreateFromUrlW`) sees a space in a URI. The fix is to encode `%`, space, `;`, control characters and non-ASCII bytes in the script, or to use the VS Code-style `\xHH` escape with OSC 633;P.
- **The raw path can carry a terminator.** A folder name holding `ESC \` or BEL ends the OSC early, and what follows is parsed as new sequences, for example a forged OSC 133 or OSC 9 notification. This applies to any folder, such as a freshly cloned repo. VS Code escapes control characters and `;` for that reason, and adds a nonce so a program that merely prints a sequence can't set the folder (`__vsc_nonce`). Encoding fixes the first part. The nonce is a larger change.
- The PowerShell script escapes the typed line in OSC 633;E (`\\`, `\x3b`, `\xHH`) but writes the path raw in 9;9. A path may legally hold `"` or a control character. The Windows Terminal doc itself writes it raw, so this is unlikely and low-impact.
- **Process cwd is not the shell's folder (this PC).** `pwsh` 7.7.0 and Windows PowerShell 5.1: after `Set-Location C:\Windows\System32`, `[Environment]::CurrentDirectory` is still `C:\` in both. After `Set-Location HKCU:\` it is unchanged. This matches the Windows Terminal doc's statement.

## 3. Fallback: read another process's folder

- **API.** `NtQueryInformationProcess(ProcessBasicInformation)` returns `PebBaseAddress`. The PEB holds `ProcessParameters`, and the current directory is a field of the private `RTL_USER_PROCESS_PARAMETERS`. The Learn pages (https://learn.microsoft.com/en-us/windows/win32/api/winternl/nf-winternl-ntqueryinformationprocess and https://learn.microsoft.com/en-us/windows/win32/api/winternl/ns-winternl-rtl_user_process_parameters) mark both "may be altered or unavailable in future versions of Windows". The documented struct has only `Reserved1[16]`, `Reserved2[10]`, `ImagePathName` and `CommandLine`. There is no documented field for the current directory. Reading it means `ReadProcessMemory` on the PEB and then on the parameters block at an offset known only from community headers, with a different layout for a 32-bit target under WOW64 (the page says to use `IsWow64Process2`). Not found: a Microsoft-documented way to read another process's current directory. I did not implement or run this probe.
- **Which process.** There is no foreground process group on a ConPTY. Candidates are the shell (the child `portable-pty` spawned) or its newest descendant. The shell's own cwd stays wrong for PowerShell (finding above). A foreground child such as `git` or `claude` has its own cwd, valid only while it runs. After `cd`, the shell's process cwd is right for cmd (it calls `SetCurrentDirectory`), and for MSYS bash it is the Windows directory behind `$PWD`.
- **Reliability.**
  - Wrong for PowerShell (both editions, measured).
  - Not available across integrity levels, such as an elevated shell read from a normal-integrity app.
  - Races a running `cd`.
  - Invalid for a WSL shell. `wsl.exe` is a Windows process whose cwd is the launch folder, and the Linux process's folder isn't in its PEB.
  - Windows Terminal's tutorial says it has no usable lookup and relies on the shells. VS Code's page says that without integration it detects the prompt "through regex" on Windows, and polls on macOS and Linux.
- **Verdict.** Use it only for cmd and Git Bash when integration is off, treat it as a hint, and never prefer it over a mark.

## 4. Reported folder is remote, WSL or UNC

- **Windows Terminal.** From the source read on 2026-12-08, `TerminalPage.cpp` duplicates a tab with `control.WorkingDirectory()` only when `Utils::IsValidDirectory(...)` is true (`GetFileAttributesExW` finds a directory). A remote path or a Linux path such as `/home/u` fails the check, so the new tab silently opens in the profile's `startingDirectory`. That is why the tutorial uses `wslpath -w`: `\\wsl.localhost\<distro>\home\u` is a valid UNC directory. `EvaluateStartingDirectory` treats a value that starts with `~` or `/` as a Linux path and does not join it to the current Windows path. `TerminalPage.cpp` also special-cases a launch target on `\\wsl$` or `\\wsl.localhost`.
- **VS Code.** The OSC 7 handler passes `uri.path` (host and scheme dropped), flagged untrusted. There is no WSL, remote or drive-letter conversion in the addon. For a `file:///C:/x` URI, `uri.path` is `/C:/x`. VS Code's own scripts use `633;P;Cwd` instead: the Bash script runs `cygpath -m "$PWD"` on Windows (so `C:/x`) and PowerShell sends `$pwd.ProviderPath`. Path conversion for other uses is `getWslPath` in `terminalEnvironment.ts`, which asks the remote backend. Not found: how the remote extension turns a remote Cwd into a link or a new-terminal folder. I did not read that code.
- **Hosts.** Neither the Windows Terminal tutorial nor WezTerm's page discusses the host part of OSC 7. kitty re-reports at each prompt and uses a custom scheme so an ssh kitten can tell remote from local.

## What this changes, for the slice

- Keep OSC 9;9 for PowerShell and cmd, and OSC 7 for POSIX shells. No new sequence is needed, and the ConPTY bundle passes them.
- POSIX scripts: encode the path (percent-encode, or send `633;P;Cwd=` with VS Code's escaping).
- In `cwd_from_osc7`, keep the host and compare it with the local machine name. Treat a different host as remote, not as a local folder. Today `file://other/home/u` becomes `/home/u`, same as a local one.
- WSL: either emit `9;9` with `wslpath -w` (documented Windows Terminal way), or map `/home/...` to `\\wsl.localhost\<distro>\home\...` and `/mnt/c/x` to `C:\x` in Marshell, since it knows the `-d` distro.
- PowerShell: also hook starship's `Invoke-Starship-PreCommand` and tolerate oh-my-posh redefining `prompt`.
- Process inspection stays a documented hint only.

## Not found / not run

- No Microsoft statement of ConPTY's general unknown-OSC rule in default mode; only the probe.
- A comparison with the inbox ConPTY (my probe hung, cause unknown).
- cmd `PROMPT` and WSL dispatcher emission through the bundled ConPTY, and a PEB read, were not run here.
- Issues #391 and #393 were not read, so the note does not tie findings to their text.
- Probe files: `%TEMP%\marshell-scout\shell-current-folder\` (outside any repo).
