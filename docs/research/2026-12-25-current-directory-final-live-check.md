# Final live check of spec #400 (current directory)

2026-12-25, integration branch `current-directory-400` at `4a822ccd`, Windows 11, dev app driven over CDP against scratch homes. Versions: Claude Code 2.1.358, Codex 0.174.0, Antigravity (agy) 1.6.4, PowerShell 7.7.1 and 5.1.

Claude Code ran with a dummy API key pointed at a closed local port, so no turn of it ever completed. Codex and Antigravity ran real signed-in turns.

## Part A: harnesses and prompts

| Point | Result |
| --- | --- |
| #606 to #608, harness exits in PowerShell, Git Bash, Command Prompt: prompt, nothing under it, keyboard in the terminal, no Resume in the row menu. Claude Code in all three shells; Antigravity and Codex in PowerShell only (Codex's row menu not opened); the palette searched in PowerShell only | pass |
| Shell ends (Command Prompt, exit 3): the bar is there | pass |
| Settings has no "Allow Marshell to Input" | pass |
| App restart: the bar is there | pass |
| #603, three lines with Ctrl+V in PowerShell 7, 5.1 and the Sidebar Shell wait for Enter; a synthetic paste event too; 200 lines held; Esc clears, and reaches a harness started later | pass |
| #603, paste from the native right-click menu | left to the lead |
| #603, several lines into Claude Code and Codex stay in the composer | pass |
| #354, Ctrl+V until the text shows: Claude Code 36 ms, Codex 100 ms | pass |
| #647, Claude Code and Codex: History shows "Go to terminal" while running, after exit Resume and Fork for Claude Code, Resume only for Codex (History has no Fork for it); Resume opens a new tab and the old terminal stays | pass |
| #647, Antigravity | History lists none of its conversations |
| #651, Git Bash with `sleep 2` in `PROMPT_COMMAND`: end, exit code and directory show when the command ends | pass; see the `cd` failure below |
| #662, Claude Code behind an `sh` launcher script in Git Bash: after it quits History offers Resume and Fork | the known limit did not show |
| #563, own agents (one only a `.cmd`, one a program; both stand-ins) launched and restarted in Command Prompt, PowerShell and Git Bash: the right file started | pass |
| #563, `npm --version` inside Codex and Antigravity | pass |
| #564, the copied lines of those two, piped to the standard input of Command Prompt, PowerShell 7, 5.1 and Git Bash shells Marshell did not open: the right file started with its arguments | pass |
| #564, the same lines pasted at an interactive console's prompt | left to the lead |
| #564, Open in system terminal for a batch file and a program (stand-ins) from Command Prompt, PowerShell and Git Bash tabs that had ended with the harness running: the right file started | pass |
| Every point in an administrator tab | left to the lead |
| The WSL halves | not part A |

## Failed: Git Bash does not follow `cd` after a launched harness exits

A Git Bash tab opened with a harness, then `/exit`, then `cd ..`: the shell moves, the tab's directory and row stay at the project folder. Seen twice (two tabs, Claude Code). In that shell `$PWD` is in `C:/...` form. A Git Bash tab opened without a harness has `/tmp/...` form (the scratch folder is under `%TEMP%`) and its `cd ..` is followed. In the launched tab `cd /c/Windows` is followed. PowerShell 7 and Command Prompt follow `cd ..` after the harness exits.

## `/resume` inside each harness

**Antigravity 1.6.4.** At the pick in its own `/resume` it sends no hook event. The next prompt sends `PreInvocation`, `PostInvocation` and `Stop` with the picked conversation's id, and no `SessionStart`. "Copy resume command" names the previous conversation until that prompt, then the picked one, so the conversation id follows without a `SessionStart`. Whether Done and Needs you go silent after it can't be judged on this version. Every row shows "Status Limited" (the version is not a recorded one), with output-based Working and Idle only: no Done, on a fresh conversation or a resumed one. A permission question in its terminal gave no Needs you, again on both.

**Codex 0.174.0.** "Copy resume command" names the picked conversation at the pick and after the next prompt. Status Limited here too. Permission not tried.

**Claude Code 2.1.358.** The same: the picked conversation is named before any prompt, and the row shows Working on the next one. Done and Needs you can't be tried without an API.

## Also seen

- After Esc interrupts a Claude Code turn that had no reply, the row stayed "Thinking" until the harness exited (seen once).

## Part B: WSL and old data

Same build. One distro was used (Ubuntu; the only other one is Docker's, left stopped), with everything under a folder of the check's own in `/tmp`, removed at the end. The distro has none of the supported harnesses, so the only program launched in it was a stand-in set up as an own agent.

| Point | Result |
| --- | --- |
| #538, a WSL tab at its first prompt, new, resumed and resumed after an app restart, and after a launched stand-in quit: no program named, no Working | pass |
| #542, `sleep 15` in a WSL tab: the row reads "Running a Command", with Working | pass |
| #552, a stopped WSL tab whose profile names another distro (a made-up one): the bar says why, its Resume starts nothing, and the restart request itself is refused; on a `wsl.exe` profile with no distro it resumes in the default distro. A running WSL tab's Restart (the mode chip, stand-in) starts again in the default distro | pass |
| #553, a WSL tab's directory: the Files pane lists it and saves a file in it. A default distro changed while Marshell runs was not tried | pass for the first; the changed default not checked |
| #608, a WSL tab's own commands: directory and exit code | pass |
| #608, the stand-in launched in WSL: it starts in the tab's directory and leaves the shell at its prompt there. It exited 7; `$?`, read by the first line typed afterwards, was 0, and the row showed no failure. A stand-in exiting 7 in a Git Bash tab gave the same. A later `(exit 5)` in the WSL tab shows as Exit 5 | pass for the directory and for the shell's own exit codes; the launched program's exit code is a question, see below |
| #651, a WSL bash with `sleep 2` in `PROMPT_COMMAND`, as an array and as a string: the row shows the end, exit code and directory within 0.1 s of the command ending, the prompt follows 2 s later (timed in the string form) | pass |
| #647, a harness started by hand in a WSL tab, and a WSL Sidebar Shell made a tab | not proved live: no supported harness in the distro. A core test, `a_command_inside_wsl_may_run_the_tabs_conversation_until_the_prompt`, is named for the first; none was found by name for the second |
| #344, `TERMINAL_BACKGROUND` equals the colour the terminal is drawn with: PowerShell and WSL tabs and the Sidebar Shell, dark `#242424` and light `#f6f5f3`; after an app restart, in light and in dark, the Sidebar Shell and a resumed WSL tab | pass |
| #344, after a theme change: a reopened PowerShell tab, a WSL tab resumed after its shell ended and a running WSL stand-in tab restarted from the mode chip have the new value. A shell that keeps running keeps the old one. History's Resume of a Claude Code conversation, in light, gives `#f6f5f3` | pass |
| #344, a WSL profile with its own `WSLENV` (`TERMINAL_BACKGROUND/w` and a variable of its own): both values arrive | pass |
| #344, forced colors and more contrast, emulated: `#000000`, the colour drawn | pass; a real High contrast theme not tried |
| #344, administrator tab | left to the lead |
| #580, a home seeded with `doctor\last-fix.json`, `usage.json`, their `.bak` files and two projects' `reference-notes.json` with `.bak`: after the start all are gone with the empty folder, `references.json` is byte for byte the same, no error logged | pass |
| #571, on that home: the app menu, the palette ("doctor" finds nothing), the sidebar and Settings > Agents name no Doctor; Instructions saves a doc, shows a changed copy's difference, puts the text back and undoes that; a side pane save works | pass |
| #571, a Claude Code prompt naming a reference: the note is added and no counter is written | pass |
| #571, an MCP tool's name on a row (no Claude Code turn completes with the dummy key), and the setup card's sentence | not checked |

Claude Code in part B ran with the same dummy key as in part A.

Question: should a shell's `$?` carry the exit code of the harness or agent it was launched with? It read 0 after an exit code of 7, in WSL and in Git Bash.

Also seen in part B:

- After a shell profile was added through the local API, not through the window, a tab's bar read "Its shell profile was removed." until the page was reloaded. Adding one through Settings was not tried.
- A slip in the check opened an Antigravity tab in the scratch home, not signed in; no turn ran and it was closed.

## Part C: looks and dialogs

App under test: this branch with the local `train-400-9` merged (`7c02809c`, fixes #671 to #674). Parts A and B ran without it. Scratch homes and a scratch repository with neutral names at `C:\lc-final-c`, so no user name shows in a screenshot. The History conversations are hand-written Claude Code transcripts. The blocked sidebar row comes from a hand-made `PermissionRequest` hook event, since Claude Code is not signed in. High contrast and forced colors are emulated over CDP. Colours and contrast are computed values, not screenshot pixels.

| Point | Result | What was seen |
| --- | --- | --- |
| #674, re-check of part A's failure | pass | Git Bash tab opened with Claude Code, `/exit`, then `cd ..`, a `cd` into a sub-folder and an absolute `cd`: row, header and Files followed each one. |
| #671 | pass | A PowerShell tab that `cd`'d into a task's worktree was counted on Remove ("Closes 1 terminal running in this worktree.") and closed with it. The other tab stayed. |
| #672 | not run | Covered by tests. |
| The two shades, computed | pass | Dark: terminals, Sidebar Shell terminal and side pane panels `#242424`; title bar, sidebar, bottom bar, app menu, Settings, History (list and detail), Instructions, the close-window dialog and peek `#191919`. Light: terminals and panels `#f6f5f3`; title bar, sidebar, bottom bar, app menu, Settings, History, Instructions and the close-window dialog `#ebe9e6`. |
| Looks (#617) | for the owner | Screenshots in dark and light of the panels, Settings, History, menus, dialogs and toast; peek and the editor's find match in dark only. There is no find match in a terminal to judge: "Search in scrollback" (Ctrl+Shift+F) did nothing, the source has no terminal search handler or add-on, and `main` has no add-on either. |
| #655 contrast, dark and light | pass | Folder names, hunk headers, a deleted file's name, the Files filter and Browser address placeholders and the blocked row: lowest 4.55 in dark, 5.12 in light. |
| #655, high contrast | fail in light | Surfaces are `#000000` or `#ffffff` and dark ratios are at least 4.74. In light, a deleted file's name and its count on a filled Changes title row are `#b02b27` on `#cccccc`, 4.06 to 1. Measured twice. |
| Forced colors | pass, one observation | System colours, focus and selection visible. The terminal areas are still painted `#242424` inside the black surfaces; not compared with an earlier build. |
| #652 | pass | After `cd` into another project, in PowerShell and in Git Bash, Instructions and "Edit this project's references" picked it. In PowerShell the Files filter placeholder changed from "search in repository" to "search in files" 196 ms after Enter. |
| #652, the Browser menu's note names the running harness | not proved | Claude Code and then Codex typed into a shell tab showed no note, which is right if their hooks are set up. Not checked further. |
| #652, "Browse…" and "Open HTML file…" | left to the lead | They open system file dialogs. |

Also seen: in a Git Bash tab the Changes panel names the folder as `/c/...` ("isn't in a git checkout"), where PowerShell tabs show `C:\...`. The header, the row and Files are right.

Also seen: with a peek open, the close-window question dimmed everything but the peek, which stayed bright above the backdrop.

Still left to the lead from part C: the two system dialogs above, the seam between the window buttons and the title bar on the real window (#617), and whether the looks are right by eye on the real screen.
