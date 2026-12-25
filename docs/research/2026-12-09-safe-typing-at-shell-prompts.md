# Typing a line at a shell prompt without bracketed paste (#411)

Date: 2026-12-09. Research for spec #400 / ticket #411 (feature (a) shell panel follows its tab, feature (b) Resume types the resume command). Read only: nothing in the repo was changed.

Question: Marshell types one line of its own (a `cd` or a resume command, no control characters), then a separate Enter, into a shell at its attested prompt that has **not** turned on bracketed paste: PSReadLine in pwsh 7 and Windows PowerShell 5.1 under ConPTY, and bash, zsh, fish as fallback. Which typed printable characters fire handlers, which predictors can change what Enter runs, can each shell report whether its edit buffer is empty, what is the safest scheme, and what stays unprovable?

Legend: **[V-src]** verified by reading the cited source or doc at the cited line. **[V-run]** verified by running it (bash 5.2.21 in a pty, this container). **[I]** inferred, not verified. Sources pinned: PSReadLine tags `v2.3.6` (pwsh 7.4/7.5 inbox) and `v2.0.0` (Windows PowerShell 5.1 inbox), zsh `232f9e5` (2026-12-08), fish-shell `96ff93d` (2026-12-08), PowerShell `master` `CharTraits.cs`, zsh-autosuggestions `master` `src/config.zsh`. bash source was not reachable from this container, so every bash claim is [V-run] on 5.2.21 or marked [I].

---

## 1. The finding that changes the design

**An attested A does not mean an empty edit buffer, in any of the four shells.** Marshell's integration emits the attested A from the prompt hook (`prompt` in `marshell.ps1`, `PROMPT_COMMAND` in bash, `precmd` in zsh, `fish_prompt` in fish), which runs *before* the line editor starts. After it, the editor can start with text already in the buffer and no byte from the user after the A:

| Shell | How the buffer is non-empty right after the attested A | Status |
| --- | --- | --- |
| All | Type-ahead: keys typed while the last command ran sit in the tty/console input queue and land in the new buffer. | [V-run] bash T1: `sleep 1`, type `abc` during it, query at the new prompt reports `line=[abc]`. [I] same for the others (it is how a tty/console input queue works). |
| PSReadLine | `AcceptAndGetNext` (Ctrl+O, **Emacs** edit mode default) makes the next `ReadLine` start with the next history item. | [V-src] `BasicEditing.cs:558-571`, `ReadLine.cs:750-754`, binding `KeyBindings.cs:300` (Emacs table, starts `:267`). Not bound in Windows mode (table `:177-262`). |
| PSReadLine | A cancelled `ReadLine` saves the line and restores it at the next call. | [V-src] `ReadLine.cs:274-284`. |
| PSReadLine | A custom key handler that throws: PSReadLine re-prompts and re-inserts the old line. | [V-src] `ReadLine.cs:398-401`. Marshell's own handler must catch everything. |
| bash | `operate-and-get-next` (C-o, default) pre-fills the next prompt. | [V-run] T5: `echo two` + C-o, next prompt's buffer is `echo two` with no user byte after the prompt. |
| bash | Continuation prompt (PS2): bash's parser holds the open quote, readline's line is empty, and no new A is emitted. | [V-run] T2: after `echo 'x` + Enter, query reports `line=[]`. A typed `cd '/p'` would join the open string. |
| zsh | Buffer stack: `push-line` (ESC-q), `print -z`, `accept-line-and-down-history` (^O, emacs) load the next buffer. | [V-src] `Doc/Zsh/zle.yo:2197-2200, 2361-2366`. |
| zsh | Continuation (PS2): `$CONTEXT` is `cont`, earlier lines in `$PREBUFFER`. | [V-src] `zle.yo:798-815, 937-941`. |
| fish | Multi-line commandline (incomplete input inserts a newline instead of executing). | [V-src] `src/reader/reader.rs` `handle_execute`, ~`4489-4570`. |

So the #411 rule "the last state change was an attested A" plus "no descendant started" is not enough for typing. Marshell must also learn the editor's state, and the answer must be **ordered after every byte already sent**, so type-ahead is counted.

## 2. The mechanism every shell supports: an in-band query key

Each shell lets the integration bind a key sequence to its own code, which runs **inside the line editor, in input order**: by the time it runs, every earlier byte (type-ahead included) has been applied to the buffer. It can read the buffer and the editor mode, and print an attested OSC reply.

| Shell | Bind | Read state | Accept without going through the user's Enter binding |
| --- | --- | --- | --- |
| PSReadLine 2.0.0+ | `Set-PSReadLineKeyHandler -Chord <key> -ScriptBlock {...}` | `[Microsoft.PowerShell.PSConsoleReadLine]::GetBufferState([ref]$line,[ref]$cursor)`, `::InViCommandMode()`; public in 2.0.0 and 2.3.6 [V-src] `PublicAPI.cs:170` (2.3.6), `:161` (2.0.0); `ReadLine.vi.cs:469` / `:480` | `[Microsoft.PowerShell.PSConsoleReadLine]::AcceptLine()` (public, `BasicEditing.cs:538`); inserting: `::Insert([string])` `PublicAPI.cs:93` |
| bash 4.0+ | `bind -x '"<seq>": fn'`, per keymap with `-m` | `$READLINE_LINE`, `$READLINE_POINT` | a macro `"<seq>": "<seq-fn><seq-accept>"` with `<seq-accept>` bound to the function name `accept-line` |
| zsh | `zle -N w; bindkey -M main/viins/vicmd <seq> w` | `$BUFFER`, `$PREBUFFER`, `$CONTEXT`, `$KEYMAP`, `$PENDING`, `$ZLE_STATE` [V-src] `zle.yo:786-941, 1119` | `zle .accept-line`: a dot-prefixed widget "can't be rebound", so a plugin's wrapper is bypassed [V-src] `zle.yo:736-739` |
| fish | `bind -M default/insert/visual <seq> fn` | `commandline` (whole buffer), `commandline -C`, `--paging-mode`, `--search-mode`, `--showing-suggestion`, `--is-valid`, `$fish_bind_mode`, `status is-interactive-read` (4.0.1+) [V-src] `doc_src/cmds/commandline.rst:106-123`, `status.rst:57` | `commandline -f execute` |

[V-run] bash: a `bind -x` query reports type-ahead (T1), a pre-filled buffer (T5), and the keymap when bound per keymap (vi-insert vs vi-command, T9). A macro that runs a `bind -x` function setting `READLINE_LINE` and then `accept-line` works (T6). A PS2 that carries a marker prints it before the query's reply, so Marshell sees "continuation" first (T2 with `PS2=$'\001\e]777;PS2\a\002> '`).

**Never send the query key unless its binding is known to be there.** [V-run] T8: an unbound `ESC[34~` in bash leaves `~` in the buffer (readline treats ESC as a meta prefix). So the prompt hook must check, at every prompt, that the binding is still Marshell's and say so in an attested property, for example `633;P;MarshellInput=1;<nonce>`. Checks: PowerShell `Get-PSReadLineKeyHandler -Bound` holds our chord with our description; bash `bind -X` lists our function on our sequence; zsh `bindkey -M main <seq>` names our widget and `$widgets[w]` is `user:w`; fish `bind <seq>` prints our function. [I] for the exact output forms; each is a documented command.

## 3. Typed printable characters that fire handlers (the question as asked)

Marshell's line holds no control characters, so Tab, Ctrl+O, Ctrl+R and Enter-in-text are out. What remains:

**PSReadLine**
- Windows and Emacs modes bind no plain printable key by default; only Alt+, Ctrl+ and function keys. [V-src] `KeyBindings.cs:177-262` (Windows), `:267-...` (Emacs). PSReadLine never turns on bracketed paste: no `2004` in its source (2.3.6 or main 3.0.0). [V-src]
- **Vi command mode binds almost every printable key**, and the mode persists across prompts (the dispatch table isn't reset in `Initialize`) [V-src] `ReadLine.vi.cs:445-507`; `#` there is `PrependAndAccept`, which **accepts the line** [V-src] `KeyBindings.vi.cs:204`, `ReadLine.vi.cs:600-607`. Typing `cd` in command mode is "change to…" commands.
- User profiles commonly bind `'` `"` `(` `{` `[` `)` `]` `}` and Backspace: PSReadLine's own `SamplePSReadLineProfile.ps1:125, 223, 256, 276` (SmartInsertQuote, InsertPairedBraces, SmartCloseBraces). Reading SmartInsertQuote: a typed `'C:\x'` comes out right, but a **path with a doubled `''` escape is mangled** (the first `'` of the pair skips over the closing quote, the second opens a new pair). [V-src] reading `:125-222`; [I] not run.
- PowerShell treats `'` `‘` `’` `‚` `‛` all as single quotes [V-src] PowerShell `CharTraits.cs:265-272`, so every one of them must be doubled inside a single-quoted path.
- No history expansion. Inside single quotes, `$`, `` ` ``, `#`, `~`, `[`, `]` are literal; `-LiteralPath` stops wildcard matching. [I] standard PowerShell rules, not re-read here.

**bash/readline**
- Emacs mode: printable keys self-insert unless the user's inputrc binds them (`magic-space`, macros). Vi command mode: letters are commands, `#` is insert-comment (accepts). [I] from readline docs, not re-read here; [V-run] that the vi-command keymap is a separate keymap the query can see (T9).
- **History expansion happens at accept time, typed or not**: [V-run] T6/T7: both the typed line and a line set through `READLINE_LINE` expand `"q!!"` to the previous command; `'it!!s'` in single quotes stays literal. So quote every argument in single quotes (`'\''` for a quote).
- Unquoted `#` starts a comment in an interactive bash (interactive_comments on by default). [I]
- In a non-UTF-8 locale with `convert-meta on`, a typed byte ≥ 0x80 can be read as Meta-key. [I]

**zsh**
- Default keymaps: printable keys self-insert. Common frameworks replace `self-insert` (`url-quote-magic`) or bind space to `magic-space` (history expansion while typing). [I] framework behaviour.
- History expansion: "anywhere on the command line, including inside double quotes (but not inside single quotes … nor when escaped with a backslash)". [V-src] `expn.yo:80-84`
- Aliases: quoting part of a word avoids alias expansion, "although there is nothing to prevent an alias being defined for the quoted form" (global aliases match any word). [V-src] `grammar.yo:603-608`. The query can check `${+galiases[w]}` for each word Marshell types.
- `CORRECT_ALL` can stop at a "correct 'x' to 'y' [nyae]?" question after Enter. [I]
- `INTERACTIVE_COMMENTS` is off by default, so `#` is literal. [I]

**fish**
- Space, `;`, `|`, `&`, `>`, `<`, `)` are bound to `self-insert expand-abbr`. [V-src] `share/functions/__fish_shared_key_bindings.fish:110-119`. Typing `cd ` expands an abbreviation named `cd`, and `abbr --position anywhere` or `--regex` (PCRE2, whole token) can match any argument. [V-src] `doc_src/cmds/abbr.rst:68-72`
- **Execute also expands the abbreviation under the cursor**, even for a line nobody typed. [V-src] `reader.rs` `expand_for_execute` (~`4575-4600`) calls `expand_abbreviation_at_cursor(0)`; the token is the raw text (quotes included) whose range `contains_inclusive` the cursor (`reader.rs:6148-6195`, `parse_constants.rs:188-190`). A trailing space after the last token puts the cursor outside every token, so nothing expands. [V-src] by reading; [I] not run.
- Single quotes: the only escapes are `\'` and `\\`, so a backslash in a path must be doubled. [V-src] `doc_src/language.rst:77`

## 4. Predictors and autosuggestions: can they change what Enter runs?

- **PSReadLine**: no. `AcceptLineImpl` disables prediction (`using var _ = _prediction.DisableScoped()`) and runs the buffer [V-src] `BasicEditing.cs:315-317`. Inline suggestions are taken only by RightArrow/End and similar. In ListView, arrowing to an item *replaces the buffer*, which the query sees. Default `PredictionSource` is `HistoryAndPlugin` on a VT console, `None` on the legacy console [V-src] `Cmdlets.cs:220-224`. Enter is `AcceptLine` in all three modes (no validation) [V-src] `KeyBindings.cs:181, 272`, `KeyBindings.vi.cs:60`; `ViAcceptLine` in command mode `:108`.
- **fish**: no. `handle_execute` clears the autosuggestion and runs the commandline [V-src] `reader.rs` ~`4562`. But (a) Enter while *navigating the pager* only closes it [V-src] ~`4492-4516`, (b) an incomplete line gets a newline, a syntax error leaves the line in place [V-src] ~`4553-4560`, (c) abbreviations, section 3.
- **zsh-autosuggestions**: no. `accept-line` is in `ZSH_AUTOSUGGEST_CLEAR_WIDGETS`; `ZSH_AUTOSUGGEST_EXECUTE_WIDGETS` is empty by default. [V-src] `src/config.zsh:24-61`. A user can add widgets to it. [I] other plugins (zsh-autocomplete) not checked.
- **bash**: readline has no autosuggestion. [I]

## 5. Safest scheme per shell

Common to all shells, on top of #411's rules (attested A, no live descendant, not held, not elevated):

1. **Hold the user's input** for the whole transaction. Keystrokes typed meanwhile are queued and written after it ends. Marshell is the only writer to the pty, so nothing of the user's lands in the middle. [I] design
2. **Attested readiness**: send nothing unless the latest prompt carried `MarshellInput=1` for this nonce (section 2).
3. **Q1, the state query**: one key whose handler replies `633;Q;<seq>;<state>;<nonce>` with `<seq>` a counter the shell increments per query, so a late reply after a timeout is never taken for a new one. Typing goes ahead only if the reply says: buffer empty, cursor 0, primary prompt (no continuation), insert/emacs keymap, no pager/search/menu, and no pending input. Timeout (say 1 s) → refuse.
4. **Insert**. Two options, and the second is safer:
   - **4a, type the line** (ruling 14 as written), then **Q2**: a second query that replies with the buffer, which Marshell compares byte for byte with what it typed. Mismatch → send the *abort* key (handler clears the buffer: `RevertLine`/`BUFFER=`/`READLINE_LINE=`/`commandline -r ''`) and refuse. This catches SmartInsertQuote, abbreviations, url-quote-magic and magic-space after the fact. It can't undo a side effect a printable-key handler already had.
   - **4b, insert in the shell**: the handler takes the line from a side channel and inserts it with the editor's API (`PSConsoleReadLine::Insert`, `READLINE_LINE=`, `BUFFER=`, `commandline -r --`), so no typed key passes through the user's bindings at all. The side channel is a one-shot file written by Marshell under `MARSHELL_HOME/run/` before it sends the key, read and deleted by the handler. That is a new file under the Marshell home, so SCOPE.md says to ask the owner first. [I] design
5. **Accept with Marshell's own key**, still a separate write (ruling: Enter separate). Its handler accepts **only** when Q2 armed it and the buffer still equals the armed text, using the non-rebindable accept (`AcceptLine()`, readline function `accept-line`, `zle .accept-line`, `commandline -f execute`). A stray accept key, from anyone, does nothing.
6. **After**: the attested C and E (`633;E` carries the line in `marshell.ps1`) let Marshell log what ran and compare it with what it meant. That is an audit, not a guard: it comes after the fact.

Per shell, what the Q1 handler checks and how the line is written:

**PowerShell (pwsh 7 + PSReadLine 2.3.x; Windows PowerShell 5.1 + PSReadLine 2.0.0)**: the case without bracketed paste.
- Q1 refuses unless: `GetBufferState` gives `''` and cursor 0; `-not ::InViCommandMode()`; `$NestedPromptLevel -eq 0` (a debugger `[DBG]` prompt also runs `prompt` and would emit an attested A); `-not $Host.IsRunspacePushed` (Enter-PSSession: the line would run remotely); PSReadLine is the active `PSConsoleHostReadLine` (it is, since PSReadLine runs the handler). Wrap the body in `try/catch`, because a throw re-inserts the old line (`ReadLine.cs:398-401`). [V-src] for the APIs; [I] that the debugger prompt goes through Marshell's `prompt`.
- Line: `Microsoft.PowerShell.Management\Set-Location -LiteralPath '<path>'`, with `'` `‘` `’` `‚` `‛` each doubled. The module-qualified name gets past an alias or function called `Set-Location` or `cd`. [I] `$PSDefaultParameterValues['Set-Location:*']` can still add parameters; the handler can refuse when it has any `Set-Location:` key. Resume: `& '<absolute path to the harness exe>' <args, single-quoted>`. A bare `claude` can resolve to a function or alias.
- Prefer **4b** here. PowerShell is the case that can't use bracketed paste, and it is where printable-key handlers in profiles are common (section 3).
- Query key: an F-key the user is unlikely to bind (for example F20, `ESC[34~`, or Ctrl+Shift+F12, `ESC[24;6~`). **Needs a live check under ConPTY**: that conhost turns Marshell's VT bytes into the right `KEY_EVENT` and PSReadLine sees `ConsoleKey.F20`, and what changes if ConPTY has turned on win32-input-mode (`CSI ?9001h`) toward Marshell. [I]

**bash 4.0+** (bash 3.2 has no `READLINE_LINE`: refuse there [I])
- Bind Q1, Q2, abort and accept in `emacs`, `vi-insert` **and** `vi-command` (the vi-command copies only reply "refuse"). [V-run] T9.
- Mark PS2: the prompt hook re-wraps `PS2` at every prompt so it starts with an attested `633;F;<nonce>`. Marshell refuses when an F came after the last A. [V-run] T2 for the ordering. HISTCMD doesn't tell PS2 from a primary prompt: [V-run] T2/T4/T5 give the same values.
- Line: `\builtin cd -- '<path>'` (`'\''` for a quote). The backslash stops alias expansion of `builtin`; Q1 refuses if `declare -F builtin` or `declare -F cd`… is set, if `shopt -q cdspell` is on (interactive `cd` "corrects" a missing directory to a near one [I]), or if `set -o history` with `histchars` changed so that single quotes no longer cover it [I]. Resume: `\command '<abs path>' …` or the absolute path.
- 4b in bash: the `bind -x` function sets `READLINE_LINE`/`READLINE_POINT`; T6 shows it accepts through a macro [V-run]. History expansion still runs at accept [V-run], so the single quotes stay.

**zsh**
- Q1 refuses unless `$CONTEXT == start`, `$PREBUFFER` empty, `$BUFFER` empty, `$KEYMAP` is `main`/`emacs`/`viins`, `$PENDING == 0`, `$ZLE_STATE` contains `insert` (not overwrite). [V-src] `zle.yo` as cited.
- Line: `\builtin cd -- '<path>'` (`'\''`). Q1 also refuses when any word Marshell types (`builtin`, `cd`, the quoted path as written) is a key in `aliases` or `galiases` [V-src] `grammar.yo:603-608`, or when `CORRECT_ALL` is set [I].
- Accept with `zle .accept-line` [V-src] `zle.yo:736-739`.

**fish 3.x/4.x**
- Q1 refuses unless `commandline` is empty, `$fish_bind_mode` is `default` (emacs bindings) or `insert`, `not commandline --paging-mode`, `not commandline --search-mode`, `not status is-interactive-read` (4.0.1+; older fish: skip the check) [V-src].
- Line: `builtin cd -- '<path>' ` **with a trailing space**, `\'` and `\\` escaped inside the single quotes [V-src] `language.rst:77`. The trailing space keeps execute from expanding an abbreviation (section 3). 4b (`commandline -r -- $line`) skips space-triggered abbreviations entirely; 4a gets them caught by Q2.

## 6. Test cases (for the ticket; each refusal with a test, as #411 asks)

Unit (core, no shell): the state machine refuses without `MarshellInput=1`, after an F (PS2) mark, on a Q reply with the wrong nonce, on a late reply with an old `<seq>`, on a Q2 mismatch (and sends abort), on a timeout. User keystrokes typed during the transaction are queued and written after it, in order.

Integration, per shell (scratch home, a pty or ConPTY, a stand-in harness; the bash cases below already ran by hand here):
1. Type-ahead: `sleep 2`, write `abc` during it → Q1 sees `abc` → refuse. (bash [V-run] T1)
2. Pre-filled buffer: PSReadLine Emacs mode `Ctrl+O`; bash `C-o` ([V-run] T5); zsh `print -z foo`; fish `commandline -r foo` from a `fish_prompt` handler → refuse.
3. Continuation: `echo 'x` + Enter → refuse (bash via the PS2 mark; zsh `CONTEXT=cont`; PowerShell and fish: the buffer holds the newline).
4. Vi command mode: `Set-PSReadLineOption -EditMode Vi` + Esc; bash `set -o vi` + Esc ([V-run] T9); zsh `bindkey -v` + Esc; fish `fish_vi_key_bindings` + Esc → refuse.
5. Mangling (4a only): PSReadLine with `SamplePSReadLineProfile.ps1`'s SmartInsertQuote and a path holding `'` → Q2 mismatch → abort clears the buffer → refuse. fish `abbr -a cd echo` → mismatch → refuse. zsh `zle -N self-insert url-quote-magic` with a path like `/tmp/a?b` → check.
6. History expansion: a path holding `!!` and `!$` in bash and zsh → runs literally ([V-run] T6/T7 shows single quotes hold in bash).
7. Shadowing: `function cd {…}`, `alias cd=…`, `function Set-Location {…}`, bash `builtin() {…}`, zsh `alias -g "'/tmp/x'"=…`, fish `abbr --position anywhere --regex '.*' x -f …` → refuse or runs the real cd.
8. Readiness lost: remove the binding (`Remove-PSReadLineKeyHandler`, `bind -r`, `bindkey -r`, `bind -e`) → the next prompt's property is gone → Marshell sends nothing (no `~` junk, [V-run] T8).
9. PowerShell nested prompts: `$host.EnterNestedPrompt()`, `Set-PSBreakpoint` hit, `Enter-PSSession localhost` → refuse.
10. Stray accept key with nothing armed → nothing happens; arm, then change the buffer, then accept → nothing.
11. Live check (Windows): the query F-key through ConPTY reaches PSReadLine as the bound chord in pwsh 7 and Windows PowerShell 5.1; same through `wsl.exe` to bash/zsh/fish.

## 7. What stays unprovable

1. **Code in the shell.** Anything the user's profile, a module or a command runs in the shell can rebind or redefine Marshell's handlers, read the nonce, or wrap `PSConsoleHostReadLine`/`accept-line`/`execute`. This is the same limit #434 records for the nonce: the scheme guards against output and key bytes, not against code.
2. **Side effects of typed keys (4a).** Q2 shows what a printable-key handler did to the buffer, not what else it did (ran a command, wrote a file). Only 4b avoids it.
3. **Other writers to the input.** On Windows any same-user process can `AttachConsole` to the shell's console and `WriteConsoleInput` keys between Marshell's writes. Rule 16 (no live descendant) covers the tab's own tree, not an outside process. On Linux, `TIOCSTI` is off by default on newer kernels (`dev.tty.legacy_tiocsti`), but not everywhere. [I] The armed-accept rule (step 5) limits the harm to "an injected key reaches the shell", which it could do anyway.
4. **What the accepted line does.** After accept: preexec hooks, `$PSDefaultParameterValues`, proxy commands, `cdspell`/`CORRECT_ALL`, `chpwd` hooks, and whether the harness at the absolute path is the one the user meant. The Q1 checks narrow this. They can't close it.
5. **ConPTY's translation** of the query key and any win32-input-mode negotiation: only a live check shows it, per Windows build. [I]
6. **That the shell reads at all.** A shell stuck in a handler never answers; Marshell only learns that from the timeout.

## 8. Short version for the ticket

- Don't treat an attested A as "safe to type": type-ahead, Ctrl+O/C-o, buffer stacks, PS2 and vi command mode all break it (section 1, three of them run in bash).
- Add a nonce-attested **query key** with a sequence counter, sent only when the prompt said the binding is present, and hold the user's input during the transaction.
- For PowerShell, which is where ruling 14 applies, prefer **inserting through `PSConsoleReadLine::Insert` from the handler** over typing keys. If typing stays, verify the buffer with a second query before a Marshell-bound accept key.
- Quote every argument in single quotes (bash/zsh: history expansion; fish: `\\`; PowerShell: double the four curly quotes too), use `builtin`/module-qualified `cd` and absolute harness paths, and end fish lines with a space.
