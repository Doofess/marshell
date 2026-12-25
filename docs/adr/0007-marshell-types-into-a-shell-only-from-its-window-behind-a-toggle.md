# ADR 0007: Marshell types into a shell only from its own window, behind a toggle

- Status: superseded on 2026-12-25 by ADR 0009: Resume of a live tab lives in History, so the toggle had no use left and is gone. What it allows below is history. (Accepted 2026-12-08, amended 2026-12-11 by #450, see "Amendment" below.)
- Date: 2026-12-08
- Supersedes in part: ADR 0001, its line that Marshell never presses Enter on its own (the `/v1/sessions/{tab}/input` section)

Until 2026-12-08 Marshell never pressed Enter in a tab, and `SCOPE.md` and ADR 0001 said so. Two features of spec #400 need it: a shell panel that follows its tab with `cd`, and a Resume on a live tab whose harness exited that types the resume command at the shell's prompt. The owner decided on 2026-12-08 to allow both, behind a Settings toggle, "Allow Marshell to Input", off by default. The research is `docs/research/2026-12-08-marshell-input-toggle.md`.

The decision:

- **Only Marshell's own window writes.** Never the local API's token routes, the `marshell` CLI or the Marshell skill. Whoever holds the token can reach those routes, and a route that presses Enter behind the token would run commands as the person for any program that reads `run/endpoint.json`. ADR 0001's rule stands for all of them: `/input`, `/fill`, `marshell send` and the skill never press Enter.
- **Only for a listed feature.** The core checks the toggle against an allow list of features, not one global switch. Today the list is that Resume alone (amended 2026-12-11). A new feature needs its own entry and the owner's word.
- **Only into a plain shell at its own prompt.** Never into a harness, a running command, an administrator tab, a held tab or a tab waiting on a permission request. The core's prompt state (OSC 133) says where the shell is.
- **Check and write as one step.** Both run under one lock, so a program that comes to the front in between can't receive the text.
- **The shell itself puts the line in and runs it** (amended 2026-12-11; this was "text as a bracketed paste, Enter as a separate write").
- **Always visible.** Each write shows a notice on the tab and puts a line in the log.

## Amendment, 2026-12-11 (#450)

An attested prompt doesn't mean an empty line: keys typed ahead, a line called back from history (PSReadLine's Ctrl+O, bash's C-o) and a continuation prompt all leave text where Marshell's line would go, and under ConPTY PSReadLine gets no bracketed paste at all, so a CR in the text becomes Enter. The research is `docs/research/2026-12-09-safe-typing-at-shell-prompts.md`. The owner's rulings of 2026-12-09 and 2026-12-10 amend the decision:

- **Resume is the only listed feature.** The Sidebar Shell no longer follows its tab with `cd` (owner, 2026-12-09); it starts in the tab's folder and stays there.
- **The shell answers first.** Marshell's integration binds four keys of its own, the CSI sequences of Ctrl+Shift+F9 to F12: a function key, which no keyboard layout renames (a Ctrl+letter chord is named by the active layout, so under a Hebrew layout PSReadLine reads Ctrl+O as Ctrl+ם). Query, insert, accept and abort each run inside the shell's line editor, in input order, and answer with a numbered reply attested with the tab's nonce. Marshell holds the person's keys for the whole exchange and writes them after it, in order.
- **The prompt says the keys are there.** Each attested prompt carries `MarshellInput=1` only while the keys are bound to Marshell's handlers, or `MarshellInput=0` with a reason, which the refusal shows. Without it Marshell sends no key, since an unbound key leaves bytes on the line.
- **Marshell never takes a key that is yours.** It binds Ctrl+Shift+F9 to F12 (and, in bash, the two hidden keys its accept uses) only while each is unbound or already Marshell's, in every keymap. A key the person bound stays theirs, and that tab offers no keys.
- **The line goes in through the editor, never key by key.** PowerShell inserts it with `PSConsoleReadLine::Insert`, bash by setting `READLINE_LINE`, both from a one-shot file under `MARSHELL_HOME/run/` that the handler deletes as it reads it and takes only when its number is the answer's own. A tab gets the file only when it started with the toggle on, and never an administrator tab. A WSL tab's bash gets its path on fd 9, as the line after the nonce, in the distro's form (`wslpath`), never through `WSLENV` (owner, 2026-12-11).
- **Accept runs only the armed line, unchanged.** A stray accept does nothing, and a changed line is taken out, never run. Once the accept has gone, Marshell never sends the abort key, and a missing answer reads "the line may have run".
- **The shell refuses what would change the line's meaning.** PowerShell: a nested prompt or a pushed runspace. bash: a function named `builtin` or `cd`, `cdspell`, history characters other than `!^#`, and input waiting on the tab. Each refusal reaches the UI in its own sentence.
- **Nothing typed since the prompt.** Marshell refuses when the person typed anything into the tab since its shell's last attested prompt, in every shell, focus reports aside: a half-typed key no shell reports (a lone Esc, Ctrl+V, an open Ctrl+R search) can't join Marshell's line. The refusal says to press Ctrl+C for a fresh prompt (owner, 2026-12-12). A key typed while a command ran and left half-typed when the prompt comes (a lone Esc, Ctrl+V, an Esc `[` or Esc `O` sequence with no final byte) still waits in the shell's editor at that prompt, so the tab stays typed in past it until Ctrl+C (#513). Keys typed while a supported or recognised harness runs in front are that harness's to read, an Esc that interrupts it included: they count as no typing and leave no key open at the prompt of the shell it returns to. That harness is the one the tab was launched as, until its launch line's end mark or the shell's next mark, or one the watcher names while the shell isn't at its attested prompt, until the shell's next mark or a reading of the same command that names none; once it leaves, a key is the shell's again (owner, 2026-12-12, #516). Three windows stay open, since closing them would take a process read per key: a key that arrives between the harness's real exit and Marshell reading its end mark or the shell's next mark; after a line that runs a harness and then a plain command (`claude; sleep 30`), a key typed in the plain command before the watcher's next pass (about a second); and a harness started in the background (`claude &`) while a built-in that starts no newer child (`read`, `Start-Sleep`) runs, for as long as that built-in runs. Any of them can leave an Esc in the shell's editor uncounted; the worst that follows is a Resume the shell refuses or doesn't answer in time, never a wrong line.
- **Which shells.** PowerShell 7 and Windows PowerShell 5.1, and Git Bash 5.1 or later (owner, 2026-12-12), the Git Bash a launched harness leaves included: its exact chain of one install's `bash.exe`, each the only child of the one before (owner, 2026-12-11). In a WSL tab, whose processes Windows can't read, the shell's attested answer stands in for the process check, with `wsl.exe` having no Windows child (owner, 2026-12-11). Resume's line in WSL, and zsh and fish, come in #450's later stages; Command Prompt never gets keys, and says so.

What stays unprovable (the note's section 7) are same-user limits that this amendment doesn't close:

- Code in the shell, the person's profile or a module can rebind or wrap Marshell's handlers and read the nonce. The scheme guards against bytes, not against code.
- Another program of the same user can write keys into the shell between Marshell's: on Windows by `AttachConsole` and `WriteConsoleInput`, on Linux by `TIOCSTI` where the kernel still allows it. The armed accept limits that to "an injected key reaches the shell", which it could do anyway.
- What the accepted line does after it runs: preexec hooks, proxy commands, and whether the harness at the absolute path is the one the person meant.

## Considered options

- **No toggle:** Resume on a live tab restarts the shell instead, and the shell panel stays where it started. Safe, and the features stay weaker.
- **One global switch, any route:** the CLI and the skill could then press Enter, and the token would be the only guard.
- **Typing without Enter only:** the person presses Enter. It leaves Resume and the `cd` unfinished at a prompt, which is the case the owner wants covered.

## Consequences

- `SCOPE.md`'s "Marshell itself never presses Enter in a terminal" now says Marshell does so only as this ADR allows. The rest of that line stands: agents developing Marshell send no input to a session the user runs.
- `docs/PLAN.md`'s input rule (the delivery rule in §2.5 and the shell panel's `cd` rule) points here. Slice #400's decisions hold the rest. Since the 2026-12-11 amendment the shell panel's `cd` rule says it never types `cd`.
- The write path is high-risk code: `marshell-reviewer` reads it before it merges.
