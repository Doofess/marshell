# #450 shell-side handlers: drafts

> Kept as evidence for #450 (2026-12-10), unverified as written: the handlers Marshell runs are in `crates/core/shell/`, checked against PSReadLine, ConPTY and the shells in `crates/core/tests/shell_integration.rs`. `diffs/` was not copied.

Date: 2026-12-09. For Marshell ticket #450 (blocked by #411). These are drafts for the local Claude Code session to review and adapt. Nothing here is committed to the repo. Each file is a whole copy of the integration script from `current-directory-400` at `cf73ba5`, with the #450 code added. `diffs/` holds the changes as unified diffs against that commit.

| File | Repo path | What changed |
| --- | --- | --- |
| `marshell.ps1` | `crates/core/shell/marshell.ps1` | Takes `MARSHELL_INPUT_FILE`; adds the query, insert, accept and abort handlers and `__MarshellInputPrompt`; `__MarshellAttestPrompt` prints the properties; `__MarshellWrapReadLine` records its own `PSConsoleHostReadLine` |
| `marshell.bash` | `crates/core/shell/marshell.bash` | Same set; `__marshell_prompt_end` prints the properties; PS2 notes it was shown |
| `marshell.zsh` | `crates/core/shell/marshell.zsh` | Same set, as zle widgets; `__marshell_precmd` prints the properties |
| `zshenv` | `crates/core/shell/zsh/.zshenv` | Takes `MARSHELL_INPUT_FILE` before your own files run, the way it takes the nonce |
| `marshell.fish` | `crates/core/shell/marshell.fish` | Same set; `__marshell_prompt` prints the properties; **also fixes the existing escape bug below** |
| `tests/cases.sh`, `tests/pty_run.py` | (not repo files) | 37 cases, each run in a real shell under a pty |

## Bug found on the branch (separate from #450, worth fixing before the release)

**In `marshell.fish` the attested marks after the first one print as text, so fish never sends an attested A.** Inside fish single quotes, `\\` is an escape for one backslash (`doc_src/language.rst:77`). So `'...\e\\\e]633;P;...'` reaches `printf` as `\e\\e]633...`: an ESC and a literal `\`, which end the first sequence, then `e]633;P;Cwd=...` printed as text. Run on fish 4.2.1, the shell at `cf73ba5` shows `e]633;P;Cwd=/tmp/exp;N0NCE` and `e]633;A;N0NCE` on screen in front of the prompt. Only `633;D` arrives intact. The affected format string is `marshell.fish:39` (`__marshell_prompt`), the only one with a terminator in the middle. Fish 3 reads single quotes the same way [I]. The draft fixes it by writing every string terminator as `\e\x5c` (fish's `printf` reads `\x5c` as a backslash; verified). This is a #434 regression, so it may deserve its own fix ticket ahead of #450. CI runs on Windows only, so no test caught it.

## The protocol the core implements

Keys Marshell writes (VT input). Each is bound by the integration and answered by one attested reply:

| Key | Bytes | Answer `ESC ] 633 ; Q ; <seq> ; <state> ; <nonce> ESC \` |
| --- | --- | --- |
| query | `ESC [ 20 ; 6 ~` (Ctrl+Shift+F9) | `ready` or `no-<reason>` |
| insert | `ESC [ 21 ; 6 ~` (Ctrl+Shift+F10) | `inserted` or `no-<reason>` |
| accept | `ESC [ 23 ; 6 ~` (Ctrl+Shift+F11) | `accepted` (then the line runs: C, E as usual) or `no-armed` / `no-changed` |
| abort | `ESC [ 24 ; 6 ~` (Ctrl+Shift+F12) | `aborted` or `no-armed` / `no-changed` |

bash also uses `ESC [ 33 ; 6 ~` and `ESC [ 34 ; 6 ~` internally for its accept macro. Marshell never sends those two.

Every prompt with a nonce and the input file prints, between `P;Cwd` and `A`:
- `633;P;MarshellInput=1;<nonce>` and `633;P;MarshellInputSeq=<n>;<nonce>`, where `<n>` is the last seq the shell used, so the next answer is `<n>+1`; or
- `633;P;MarshellInput=0;<nonce>` and `633;P;MarshellInputWhy=<reason>;<nonce>`, for the UI (#415/#416). Reasons: `no-bash3`, `no-readline`, `no-promptvars` (bash); `no-zle` (zsh); `no-language`, `no-psreadline`, `no-readline`, `no-pushed`, `no-bind` (PowerShell).
- Nothing at all when `MARSHELL_INPUT_FILE` was not set, which means the setting is off. cmd has no integration, so it is refused in the core.

One-shot file: `MARSHELL_INPUT_FILE` names it. The shell reads it into a global and removes the variable from the environment, as it does the nonce. It holds two lines, UTF-8, no BOM: the seq the insert's answer will carry (`<n>+1` at that point), then the line. The handler reads it and deletes it before anything else, and refuses (`no-file`) if the seq doesn't match, so a stale file is never used. **The core should delete the file itself after any answer other than `inserted`, and on timeout**, since a refused or unanswered insert in Vi command mode leaves it in place. Under WSL the core passes the Linux path (for example through `WSLENV` with `/p`) [I].

Transaction, all under #411's lock with the person's keys held:
1. The latest attested prompt had `MarshellInput=1`. Note its `MarshellInputSeq` as `n`.
2. Send query. Expect `Q;n+1;ready`.
3. Write the file `n+2\n<line>`. Send insert. Expect `Q;n+2;inserted`.
4. Send accept. Expect `Q;n+3;accepted`, then the usual C.
5. On any other answer, a wrong seq or a timeout: send abort if step 3 answered `inserted`, delete the file, refuse.

The line itself, built by the core (#450 quoting rules): PowerShell `Microsoft.PowerShell.Management\Set-Location -LiteralPath '<p>'` with `'` `‘` `’` `‚` `‛` doubled; bash and zsh `\builtin cd -- '<p>'` with `'\''`; fish `builtin cd -- '<p>' ` with `\'` and `\\`, **ending in a space** (the fish insert handler refuses a line without one).

## What each shell checks

| Check | PowerShell | bash | zsh | fish |
| --- | --- | --- | --- | --- |
| buffer empty, cursor 0 | `GetBufferState` | `READLINE_LINE`, `READLINE_POINT` | `BUFFER`, `CURSOR` | `commandline`, `commandline -C` |
| primary prompt | (multi-line input stays in the buffer) | PS2 sets `__marshell_input_cont` through promptvars | `CONTEXT=start`, empty `PREBUFFER` | (multi-line stays in the buffer) |
| not Vi command mode | `InViCommandMode()`; command-mode table bound to answer `no-vicmd` | vi-command keymap bound to answer `no-vicmd` | `KEYMAP`; vicmd bound to answer `no-vicmd` | `fish_bind_mode` insert, or default with default bindings |
| pager, search, menu | (buffer non-empty) [I] | n/a | `KEYMAP` must be main/emacs/viins; `REGION_ACTIVE` | `--paging-mode`, `--search-mode`, `status is-interactive-read` |
| pending input | no public API (held input covers it) | `read -t 0 </dev/tty` | `PENDING` | no API (held input covers it) |
| shell-specific | `NestedPromptLevel` 0, not `IsRunspacePushed`, no `PSDefaultParameterValues` key that matches Set-Location | no `cd`/`builtin` function, no `cdspell` | no `CORRECT_ALL`, no `builtin` function, no alias or global alias on any word of the line (insert), overwrite mode refused | line ends with a space (insert) |
| insert | `PSConsoleReadLine::Insert` | `READLINE_LINE=` | `BUFFER=` | `commandline -r --` |
| accept | `PSConsoleReadLine::AcceptLine()` | macro: `bind -x` function, then a hidden key bound to `accept-line` only when armed | `zle .accept-line` | `commandline -f execute` |

Rebinding: every prompt binds the keys again (builtins, no fork), so the property is true whenever it is printed. That covers an `EditMode` change, which resets every PSReadLine binding, `bindkey -e/-v`, `fish_vi_key_bindings` and an inputrc reload. The cost: a binding the person made themselves on Ctrl+Shift+F9 to F12 is taken back at each prompt. ADR 0007's amendment should name that.

## Verified, and how

Ran `tests/cases.sh` in this container (Linux, pty): **37 of 37 pass**. bash 5.2.21: 13 cases. pwsh 7.4.6 with PSReadLine 2.3.5: 8 cases. zsh 5.8 (static build): 9 cases. fish 4.2.1: 7 cases. The cases are: happy path (a path with spaces and `!!` in bash/zsh/fish; in PowerShell a path with `'` and curly quotes, run with a quote-pairing key handler bound), type-ahead, PS2 / continuation, Ctrl+O and `print -z` pre-fill, Vi command mode, stray accept and abort with the person's text in the buffer (nothing runs, nothing is cleared), abort after insert, a changed buffer, a wrong seq, a control character in the line, cdspell, a `cd` function, pending input, nested prompt, `PSDefaultParameterValues`, a global alias on the quoted path, `CORRECT_ALL`, an open pager, a fish line without the trailing space, and a fish `abbr --position anywhere --regex '.*'` that doesn't touch the inserted line. Every case also checks that the one-shot file is gone afterwards. Syntax: `bash -n`, `zsh -n`, `fish -n` and PowerShell's parser accept all the drafts.

To run it: `DRAFT=<this folder> PWSH=<pwsh> ZSH=<zsh> FISH=<fish> bash tests/cases.sh`. Shells whose variable is unset are skipped. pwsh on Linux asks the terminal for the cursor position at start, and `pty_run.py` answers that.

## Not verified ([I])

1. **ConPTY**: that conhost turns `ESC [ 20 ; 6 ~` … `ESC [ 24 ; 6 ~` into Ctrl+Shift+F9 … F12 key events that PSReadLine matches, in pwsh 7 and Windows PowerShell 5.1, and what changes if ConPTY has turned on win32-input-mode (`CSI ? 9001 h`) toward Marshell. Here .NET on Linux decoded them. This is #450's live check.
2. **Windows PowerShell 5.1 / PSReadLine 2.0.0** was not run. By its source the APIs used are public there (`GetBufferState`, `Insert`, `Delete`, `AcceptLine`, `InViCommandMode`; `Set-PSReadLineKeyHandler -ViMode`). `New-Object Text.UTF8Encoding $false` and `[IO.File]` work on 5.1 [I].
3. **WSL**: the keys passing through `wsl.exe`'s ConPTY to bash/zsh/fish, and the Linux-side path of the input file.
4. **fish 3.x** (raw-sequence bindings, no `status is-interactive-read`) was not run. bash 4.0-4.4 and bash 3.2's `MarshellInputWhy=no-bash3` path were not run.
5. In PowerShell, an open MenuComplete or incremental search when the query key arrives: the draft relies on the buffer being non-empty then.
6. `$global:NestedPromptLevel` read from a key handler: worked in pwsh 7.4 (`no-nested` case). Not run in the debugger's `[DBG]` prompt.
7. Same-user processes that write into the console or tty (AttachConsole + WriteConsoleInput, legacy TIOCSTI) can send these keys too. Accept only runs a line the insert armed, and insert only takes a file whose seq matches, so the most such a process can do is make the shell answer.
