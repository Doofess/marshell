# Live check: tabs follow their current directory, and Resume brings back what was running (#400)

- Date: 2026-12-24, about 14:29 to 14:51 local.
- Build: `current-directory-400` at `71ae4d17`, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch folder (`<scratch>` below) holding `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `MARSHELL_CLAUDE_SETTINGS` and the other homes; CDP on 9333. Onboarding allowed hooks, status and the skill for Claude Code, Codex and Antigravity, every preview path inside the scratch.
- Data: `<scratch>\d\repo a%20 ü` (a git checkout with `sub`), `<scratch>\d\plain dir`, this worktree under `.claude/worktrees` for #520, and `/tmp/lc-400` in the Ubuntu distro. Claude Code 2.1.358, Codex 0.174.0, Antigravity 1.5.25 (1.6.4 after it updated itself). No sign-in was copied and nothing was signed in to.
- How it was driven: the webview over CDP, and the app's own API and terminal socket called from inside the page to open tabs and type into them. The app was restarted twice with `live-check.ps1`, which kills it and does not quit it. Forced colors were emulated.

## Results

22 pass, 0 fail, 42 left to the lead, 0 not reached.

| Check | Result |
|---|---|
| #406 Claude Code in a shell tab is named | pass: `claude` typed in PowerShell 7 read "Claude Code" with its mark; after Ctrl+C twice the row read "PowerShell 7" again |
| #416 `cd` moves pane, label and header (PowerShell, Git Bash) | pass, with spaces, `%20` and `ü` in the path; in a checkout Files shows the checkout's root |
| #495 no hollow Idle circle on PowerShell and the Sidebar Shell | pass (see finding 3) |
| #413 row and header, keyboard and forced colors | pass: switching by the palette; rows have no arrow keys, as before this spec |
| #521 / #520 worktree among many | pass: the tree listed within seconds. The blank panel did not happen, so the error path was not run |
| #520 `POST …/tree` | recorded: 200 every time (a repeat took 9 ms), none pending, no 500. The hang did not reproduce, so its root cause is still open |
| #525 new Sidebar Shell opens in the focused tab's directory | pass |
| #489 Sidebar Shell reachable and named | pass: Ctrl+Shift+S, Shift+Tab to the move button, visible in forced colors |
| #501 Sidebar Shell header | pass: "PowerShell 7", no folder, "Move PowerShell 7 to the list". "Sidebar Shell" before the name is known was not observed |
| #415 Resume bar, keyboard and forced colors | pass, by `press_key` alone. Ended bar: switching to the tab through the palette puts focus on Resume, Enter resumes. Live bar: focus stays in the terminal, which takes Tab, and Ctrl+Tab moved nothing; Ctrl+Shift+K, "Resume this session", Enter resumed. Forced colors show the text and the focus ring |
| #450 ConPTY 1, `ESC[24;6~` | pass in PowerShell 7 and Windows PowerShell 5.1: the bound handler ran |
| #450 ConPTY 2, `ESC[34~` | pass in both: nothing happened |
| #450 ConPTY 3, bracketed paste | pass in both: `ab` ran, `cd x` stayed on the line |
| #450 ConPTY 4, focus in MSYS2 bash | pass, with a difference: nothing appeared with reports off. After `printf '\e[?1004h'` at the prompt only a visual bell came back, not `^[[I`; under `cat -v` `^[[O^[[I` appeared. Focus moved only inside the webview |
| #434 `type ssh` in Git Bash | pass (the ticket states no expected output): "ssh is /usr/bin/ssh", and no SSH line |
| #416 WSL shell moves pane, label and header | pass (bash) |
| #416 distro directory shows its files | pass |
| #400 zsh and fish report their directory | left to the lead (owner present) |
| #434 nonce marks in zsh and fish | left to the lead (owner present). In bash, `env` had no `MARSHELL_NONCE` |
| #407 Changes reads a distro repo | pass: `\\wsl.localhost\Ubuntu\tmp\lc-400\repo`, the one uncommitted file |
| #497 link to a mapped network drive | left to the lead (no mapped drive on this PC) |
| #408 Antigravity setup rerun from partial | pass: with `Stop` removed from the scratch `hooks.json`, "Set up again" previewed that one block and wrote it (finding 1) |
| #416 "Allow Marshell to Input" switch | pass: off by default, the help line exact, reached by Tab, Space turns it on, visible in forced colors |
| #416 / #415 the switch changes a live bar | pass: off, "Resume restarts the tab with this command." and Resume; on, Resume disabled with "Its harness never said which folder it worked in…" and "Check again" (finding 5) |
| #530 / #534 "Copy resume command" | pass: PowerShell `Set-Location -LiteralPath '<dir>' -ErrorAction Stop; & claude --continue`; Git Bash `cd '<dir>' && claude --continue`, and that `cd` works in Git Bash |
| #413 sign-in: row follows Claude Code started elsewhere | left to the lead. Shown: after `Set-Location` then `claude`, header and row read the new folder and the row "Claude Code" |
| #416 sign-in: `Set-Location <dir>; claude` one-liner | left to the lead. Shown: at the first-run screen the pane stayed at the launch directory (no hook before login); after exit the tab moved to `<dir>` |
| #416 sign-in: Resume after a restart | left to the lead. Shown: a tab launched as Claude Code offered and ran `claude --continue` in its directory. A `claude` typed at a shell and stopped at its first-run screen came back as a plain shell: no conversation was recorded, which `resume_plan.rs` answers with the shell |
| #416 sign-in: typed Resume with the switch on | left to the lead. Shown: the bar's two states above; nothing was typed by Marshell |
| #415 sign-in: the bar shows exactly what runs | left to the lead. Shown: the launched tab's bar said `claude --continue` in its directory and Claude Code started there |
| #495 sign-in: idle Claude Code tab | left to the lead. Shown: a launched tab at the first-run screen reading "Idle · Status Limited" has no circle; a typed one reading "Status limited" has a dotted one |
| #400 sign-in: hook before the watcher | left to the lead |
| #478 `claude -p` in the background | left to the lead |
| #478 Antigravity print mode | left to the lead |
| #420 denied request | left to the lead |
| #422 harness under `bun`, `deno` or `node` | left to the lead |
| #423 Antigravity interrupt | left to the lead |
| #415 sign-in: the typed Resume | left to the lead |
| #450 query key and typed Resume, both PowerShells | left to the lead |
| #450 typed Resume in Git Bash | left to the lead |
| #400 A10.3, A10.4 | left to the lead |
| #410 Antigravity resume folders | left to the lead |
| #527 own agent's History row | left to the lead |
| #532 own agent's search result and bookmark | left to the lead |
| #530 paste a WSL tab's copied line | left to the lead |
| #530 "Open in system terminal", WSL | left to the lead |
| #408 three harnesses named in WSL | left to the lead (starting one writes the distro's real home) |
| #408 Grok Build in WSL | left to the lead |
| #400 harness typed in a WSL tab | left to the lead |
| #400 WSL tab's first note | left to the lead |
| #400 typed `wsl` in PowerShell | left to the lead |
| #423 WSL harness exits | left to the lead |
| #431 History Resume through a symlink | left to the lead |
| ssh host: #416, #413, #434 (`~^Z`, `ssh.exe &`, `Start-Process`), #400 (`start ssh`, OpenConsole, remote marks) | left to the lead, 8 items |
| UAC: #415, #533, #400 elevated `node` | left to the lead, 3 items |
| Console | From the check's own calls: one 422, the 409s from asking a live tab for its resume plan, and `TextDecoder` errors from a callback of the check's. Two 409s came when the switch was turned on, with no call of the check's. The 404s on `/tree` are finding 4 |

## Findings

1. The Antigravity repair sheet's headline names the wrong file: "Repair the hook entries Marshell added in …\antigravity-cli\settings.json." while the missing hooks, and the diff under it, are in `config\hooks.json` (`src/features/agents/agentsState.ts`, the headline uses `settings_path`). Not fixed.
2. An idle shell reads as working until its first command: "Running bash" / Working on a new Git Bash tab, on one left after Claude Code exited (the API said it was at a prompt) and on a resumed one, and "Running wslhost" on a resumed Ubuntu tab. It cleared on the first command. Not compared with `main`. Not fixed.
3. A plain PowerShell or Git Bash row's accessible name ends "…, Idle.", where #495's prose says a plain shell at its prompt says nothing about idleness. Its acceptance criteria speak only of agent tabs. Not fixed.
4. A Git Bash tab under `%TEMP%`, resumed after a restart, reports `/tmp/…` (MSYS mounts `%TEMP%` there), and Files and Changes say "Marshell can't tell where /tmp/… is on this PC", though the same tab worked before the restart. The owner's ruling 32 leaves `/tmp` paths unmapped (`resume_plan.rs`); the scratch folder's place under `%TEMP%` triggers it. Not fixed.
5. Turning "Allow Marshell to Input" on takes Resume away from a live tab whose harness recorded no folder: with it off the tab offers a restart, with it on Resume is disabled. Seen only with a harness stopped at its login. For the lead to judge. Not fixed.

## Side effects on this PC

- Running `agy` in a tab let the real Antigravity update itself, 1.5.25 to 1.6.4.
- PSReadLine's history is not redirected: a few of the check's first commands went into the real history file.
- The Ubuntu distro was stopped before the check and is running now. `/tmp/lc-400` is still in it.
- `~/.claude/settings.json` kept its modified time.
