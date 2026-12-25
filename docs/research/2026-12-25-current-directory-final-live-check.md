# Final live check of spec #400 (current directory)

2026-12-25, integration branch `current-directory-400` at `4a822ccd`, Windows 11, dev app driven over CDP against scratch homes. Versions: Claude Code 2.1.358, Codex 0.174.0, Antigravity (agy) 1.6.4, PowerShell 7.7.1 and 5.1.

Claude Code ran with a dummy API key pointed at a closed local port, so no turn of it ever completed. Codex and Antigravity ran real signed-in turns.

## Part A: harnesses and prompts

| Point | Result |
| --- | --- |
| #606 to #608, harness exits in PowerShell, Git Bash, Command Prompt: prompt, nothing under it, keyboard in the terminal, no Resume in the row menu | pass |
| Shell ends (Command Prompt, exit 3): the bar is there | pass |
| Settings has no "Allow Marshell to Input" | pass |
| App restart: the bar is there | pass |
| #603, three lines with Ctrl+V in PowerShell 7, 5.1 and the Sidebar Shell wait for Enter; a synthetic paste event too; 200 lines held; Esc clears, and reaches a harness started later | pass |
| #603, paste from the native right-click menu | left to the lead |
| #603, several lines into Claude Code and Codex stay in the composer | pass |
| #354, Ctrl+V until the text shows: Claude Code 36 ms, Codex 100 ms | pass |
| #647, Claude Code and Codex: History shows "Go to terminal" while running, Resume after exit, Resume opens a new tab and the old terminal stays | pass |
| #647, Antigravity | History lists none of its conversations |
| #651, Git Bash with `sleep 2` in `PROMPT_COMMAND`: end, exit code and directory show when the command ends | pass |
| #662, Claude Code behind an `sh` launcher script in Git Bash: after it quits History offers Resume and Fork | the known limit did not show |
| #563, own agents (one only a `.cmd`, one a program; both stand-ins) launched and restarted in Command Prompt, PowerShell and Git Bash: the right file started | pass |
| #563, `npm --version` inside Codex and Antigravity | pass |
| #564, the copied lines of those two, fed to Command Prompt, PowerShell 7, 5.1 and Git Bash shells Marshell did not open: the right file started with its arguments | pass |
| #564, Open in system terminal for a batch file and a program (stand-ins, tabs ended by an app restart): the right file started | pass |
| Every point in an administrator tab | left to the lead |
| The WSL halves | not part A |

## Failed: Git Bash does not follow `cd` after a launched harness exits

A Git Bash tab opened with a harness, then `/exit`, then `cd ..`: the shell moves, the tab's directory and row stay at the project folder. Seen twice (two tabs, Claude Code). In that shell `$PWD` is in `C:/...` form. A Git Bash tab opened without a harness has `/tmp/...` form and is followed, and `cd /c/Windows` is followed in either. PowerShell 7 and Command Prompt follow `cd ..` after the harness exits.

## `/resume` inside each harness

**Antigravity 1.6.4.** At the pick in its own `/resume` it sends no hook event. The next prompt sends `PreInvocation`, `PostInvocation` and `Stop` with the picked conversation's id, and no `SessionStart`. "Copy resume command" names the previous conversation until that prompt, then the picked one: the tab does not go silent. Every row shows "Status Limited" (the version is not a recorded one), with output-based Working and Idle only: no Done, on a fresh conversation or a resumed one. A permission question in its terminal gave no Needs you, again on both.

**Codex 0.174.0.** "Copy resume command" names the picked conversation at the pick and after the next prompt. Status Limited here too. Permission not tried.

**Claude Code 2.1.358.** The same: the picked conversation is named before any prompt, and the row shows Working on the next one. Done and Needs you can't be tried without an API.

## Also seen

- After Esc interrupts a Claude Code turn that had no reply, the row stays "Thinking" until the harness exits.
