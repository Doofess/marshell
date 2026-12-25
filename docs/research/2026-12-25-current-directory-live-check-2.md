# Live check 2: the Resume bar and the lines Marshell hands out (#400)

- Date: 2026-12-25, from about 07:21 local.
- Build: `current-directory-400` at `155e9e7d`, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch folder (`<scratch>` below) with `MARSHELL_HOME=<scratch>\mh`, `MARSHELL_CLAUDE_SETTINGS=<scratch>\home\Marshell\proj\.claude\settings.local.json` and the other homes; CDP on 9333. No sign-in was copied and nothing was signed in to. Claude Code 2.1.358, Codex 0.174.0, Antigravity CLI 1.6.4 (not launched).
- How it was driven: the webview over CDP, and the app's own API and terminal socket called from inside the page. Some presses were DOM clicks, the rest `press_key`. A recheck was delayed inside the page where a check needed time before the answer. The app was stopped and started again three times. Forced colors and reduced motion were emulated. The dev window was never brought to the front.

## Results

18 pass, 3 fail, 5 not run.

| Check | Result |
|---|---|
| #557 / #554 a new prompt re-asks (PowerShell, Git Bash) | **fail** (finding 1). PowerShell passes: empty Enter took `number` 3 to 4, Ctrl+C on a half-typed line 4 to 5, one ask each (200), the bar back to its plan. Ctrl+L (both shells) and a resize (PowerShell): number unchanged, no ask. Git Bash numbers change but most asks are refused and the bar stays so |
| #554 a prompt drawn again inside one line | pass: a key handler calling `InvokePrompt`, and Ctrl+L, left `last_exit` 3 and `number` 25; the next command read exit 5, number 26 |
| #554 a tab restarted at a prompt | pass: the new process's row read `unknown`, nothing from the old prompt |
| #554 / #557 `.bat` with echo on in Command Prompt | **fail** (finding 2). 400 `echo` lines: numbers 36 to 438, 2 plan requests, 0 changes to the bar, terminal height unchanged. 150 `ping` lines: 27 and 30 requests in two runs, 12 and 14 changes to the bar; correct within about 0.1 s of the end |
| #554 fish and zsh | not run: Ubuntu has neither, nothing installed |
| #557 answer time | pass for PowerShell and Git Bash, figures below; WSL not measured (a live WSL plan needs a harness run in the distro). None stayed pending |
| #548 a refusal that clears by itself | pass: a press during `ping -n 8` read "The shell isn't at its prompt.", Resume disabled; the bar asked again at the prompt; a click 200 ms after the change sent nothing, one past 1.8 s restarted |
| #548 / #555 the live region | pass, every record `polite`, none `assertive`: an unasked change says the new sentence; "Check again" that clears says nothing extra (focus goes to Resume); closing a tab while a note waits gives "Closed Command Prompt." then the note; a menu's Resume on a refused bar whose recheck passes gives the tab's name, "Press Resume to run what the bar shows.", then the note 1.5 s later (see also below) |
| #555 Resume on a tab not selected | pass by the row menu: a refused bar is shown and rechecked, the reason is said, nothing starts; an unheard note: shown, nothing starts; an ordinary stopped tab: "Resumed" at that press. The palette has no Resume for a tab that is not selected ("Resume this session" is the selected one) |
| #556 palette, then Esc, ended tab | pass for focus only: "Check again", palette opened before the answer, answer, Esc: `activeElement` is Resume. That plan had no note, so "not also said" is not proven. On a live tab the note is said and the terminal keeps the keys |
| #556 a palette command that opens a panel | not run: no ended tab in the scratch had a plan with a note to say |
| #556 a browser page holds the keys | pass as far as the DOM shows: the page reported focus, the note was said once when the answer came, and no focus-lost event followed Resume's `focus()`, though the app document's `activeElement` became Resume. With the page hidden and closed, "Check again" put focus on Resume and said nothing. The window was in the background, so where real keys go is the owner's |
| #556 under the administrator Reopen bar and Departures | not run: neither was attempted, because no ended plan with a note was available |
| #548 reduced motion, a pane over the terminal | pass: 0 asks under it over two prompts, one ask on return |
| #540 Restart where Marshell can't type | pass. Integration off, new tab: "This shell doesn't offer Marshell a way to type its line, so Resume restarts the tab with this command.", and Resume started `claude --continue`. Tabs with no recorded folder offer a Restart too (PowerShell pressed: restarted). Command Prompt: "Command Prompt has no safe way to take Marshell's line, so Resume restarts the tab with this command.", and Resume started Claude Code. `cmd /k` inside PowerShell: the press reads "The shell isn't at its prompt." and nothing is ended, which is #540's rule that a program in front wins (the checklist's example expected a Restart) |
| #536 twenty plans with other console programs running | pass: 20 of 20 answered 200, 22 to 28 ms, with two `ping -t` in other tabs |
| #541 a stopped administrator tab | not run: owner |
| #543 full path in Command Prompt | pass: the plan's line was the harness's full path, quoted, then `--continue`. The launcher's line was not read on its own |
| #549 a path cmd can't start | pass: a folder with a space and two `%` shows "Command Prompt can't start a program whose path has a space and more than one %. Use PowerShell." and nothing starts; a program with no ending shows its own sentence in the launcher |
| #544 WSL profile with no distro | pass: Copy gave `cd '/mnt/c/.../proj' && claude --continue`. No tab was opened in WSL: an ended PowerShell tab's profile was rewritten through the API to `wsl.exe` with no distro, its folder a Windows one, and the clipboard call was captured in the page. A tab really opened in the default distro, with a distro folder, was not tried |
| #546 "Open in system terminal", another distro | not run: the only second distro is `docker-desktop` |
| #539 no "Idle" on a plain shell | pass on rows, the rail and the palette's "Go to" rows. The all-terminals menu: no use of it found in the app (only a story imports it) |
| #539 "Read status" | **fail** (finding 4), as on `main`: nothing is said |
| #537 headlines name the hooks file | pass for the repair headline, Codex (`hooks.json`) and Antigravity (`config\hooks.json`), after removing one entry from each scratch file. The "Already set up" headline has no button to reach it once installed |
| Keyboard and forced colors | pass, narrowly: a live tab's plan bar and an exited tab's plan and refused bars seen in forced colors (no "Ended last time" bar); Tab from Resume reaches "Check again" with a 2 px ring; clipping measured on the live plan bar only. A toast covers bar text for a few seconds (finding 5) |
| PSReadLine history | pass: the real `ConsoleHost_history.txt` kept its size and write time |

## Figures

- Plan request, median of ten: PowerShell 23.6 ms (22.6 to 24.2), Git Bash 35.9 ms (35.1 to 40.6). WSL: not measured (the rewritten ended tab of the #544 row answered in 1.9 ms, naming a Windows folder, which says nothing about a WSL tab).
- Echo batch: 2 plan requests, at most 1 out. Per-program batch: 27 requests (17 answered 200, 10 answered 409) and 30 (17 and 13), at most 1 out.
- Prompt numbers: PowerShell 3, 4, 5; Git Bash 8 to 16 over eight prompts; Command Prompt 36 to 438.

## Findings

1. **Git Bash: the ask at a new prompt is refused, and the bar stays refused** (#557, with #554). Launch Claude Code in a Git Bash tab, leave it with Ctrl+C twice, select the tab, press Enter at the empty prompt. The ask answers 409 "A program runs in the terminal.", Resume is disabled and nothing asks again (watched 20 s) until "Check again" or a later prompt. 7 of 8 new prompts in one run, 4 of 4 in another. The same ask sent about 0.1 s or more after Enter answers 200, so it seems to land while bash is still drawing its prompt; the cause is not proven. The process tree at rest held the launcher shells only.
2. **Command Prompt: a batch file that starts a program per line makes the bar flicker** (#554, with #557). With a Resume bar on screen run a `.bat` of 150 `ping -n 1 127.0.0.1 >nul` lines with echo on. From about 0.7 s into the roughly 2 s batch the bar swaps between its plan (112 px) and "A program runs in the terminal." with Resume disabled (83 px) about every 0.1 s (0.05 to 0.17 s), 12 and 14 changes in all; the live region says the refusal and then the note. The terminal's height did not change. It ends on the right plan.
3. **A React "Maximum update depth exceeded" error, once** (likely #554's frame for every prompt; not proven). It came during the first 400-line `echo` batch, stack `useSessions.ts` `set`, `apply`, `events.ts`. The app went on working.
4. **"Read the focused terminal's status" says nothing** (the #539 check; `origin/main` is the same, so no ticket of this spec). Select a plain shell tab, press Ctrl+Shift+G: the live region does not change, on two tabs. The palette does not list the command. Nothing passes `SessionAnnouncer` its `statusRequest`.
5. **A refusal's toast covers the Resume bar** (not compared with `main`). On an exited tab remove its folder, press Resume: the toast with the reason sits over the bar's reason and part of both buttons for a few seconds.

For the lead to judge:

- **A menu's Resume on a live tab whose bar had never been shown** (#555). Launch Claude Code in a PowerShell tab while another tab is selected, leave it with Ctrl+C twice, then Resume from its row menu: the tab is shown, nothing starts, focus is in the terminal, and the live region says the tab's name only, with no "Press Resume..." and no note.
- **`cmd /k` inside PowerShell** (#540): the checklist expects a Restart, the app refuses. That matches the ticket's "a program in front wins" rule.

## The first check's five findings

1. Antigravity's repair headline named the wrong file: fixed, it names `config\hooks.json` (#537).
2. An idle shell reads as working: still so ("Running bash", Working, on Git Bash after Claude Code exited and on a resumed one).
3. A plain shell row's label said "Idle": fixed (#539).
4. Git Bash under `%TEMP%` resumed after a restart reported `/tmp/...`: not seen; the prompt showed the `~/AppData/...` path and Files listed the project.
5. The switch took Resume from a live tab with no recorded folder: fixed (#540).

## For the owner

| Step | Should see |
|---|---|
| In a WSL tab, start a harness, leave it, press Resume | a Restart or a typed line that works (#540); the plan shows within a moment (#557) |
| Paste the copied line of a default-distro WSL tab into that distro | the harness starts in the folder |
| On a WSL tab whose folder is in a second real distro, "Open in system terminal" | its refusal sentence (#546) |
| Close an administrator tab, open Reopen; open Departures; then return to a rechecked ended tab | the note is said once; a press on Resume before it runs nothing (#556) |
| Stop an administrator tab, Resume from its menu | its bar first (#541) |
| With the window in front and a browser page focused, "Check again" on a Resume bar, click into the page before the answer, then type | the keys stay in the page (#556) |
| With a screen reader, the live-region sequences above | each said once, politely |

## Left behind

- `<scratch>` is left in place.
- The Ubuntu distro was stopped before the check and was started for the WSL steps. `/tmp/lc-400-2` is in it, empty. The first check's `/tmp/lc-400` was already missing when this check looked; nothing was deleted.
- `~/.claude/settings.json` kept its write time, and `agy --version` stayed 1.6.4.
