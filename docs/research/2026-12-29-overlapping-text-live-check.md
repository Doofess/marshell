# Overlapping text live check (#745, #753, #751, #750)

- Date: 2026-12-29, about 13:02 to 13:19 local time.
- Build: `02572d60` (the tip of `fix-overlapping-text-745`) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: the scratch homes `live-check.ps1 start` sets, in the session scratchpad's `lc-overlap`, with CDP on port 9333. The app was also started with a scratch `APPDATA`, and a probe session showed that the app's PowerShell saves its history inside the scratch home, so the owner's history file was never written or opened. Onboarding: every provider skipped. Notifications off through `/v1/settings`.
- Data: commands typed in the terminals. The harness is a stand-in: `lc-overlap-standin\node_modules\@sourcegraph\amp\cli.js`, which runs a copy of `fake-agent.exe` (built in another worktree, from the #745 check) with `full-screen 20000` and is detected as Amp. Vim is Git for Windows' own, with `-u NONE -i NONE -n`.
- How it was driven: the `webview` MCP server. Terminals were read from the xterm buffers (`Terminal.prototype` patched in the page). Keys went through `term.input()`. The window's size was the emulated viewport: 1600x600 gives a 36x8 panel, 1600x900 a 36x14 panel and a 183x49 tab. One CPU throttle of 6x, one trace for its screenshot frames, forced colors emulated (not a real high-contrast theme). No desktop input.

## Results

| Check | Result |
| --- | --- |
| 1. Ordinary tab: Ctrl+L, a command, shorter to the last row (49 to 20 rows), taller, two commands | Pass. All 45 buffer lines from before the resize unchanged at the same places; 51 after. |
| 1. Sidebar Shell, 36x14 to 36x8 and back | Pass. `old 1` to `old 34` (Ctrl+L itself takes the visible rows), `mid 1` to `mid 7` and both commands whole and in order. |
| 1. Then fold and open, reload, "open as a terminal" | Pass. The same lines after each: identical after fold and open, the same markers after the reload, and at 183x49 all 49 lines before the prompt identical. |
| 1. Command Prompt (a tab) | Pass, with `cls` in place of Ctrl+L, which cmd only prints as `^L`. 44 lines unchanged, 52 after. |
| 2. #750: command waiting, panel taller, folded before the output, opened, two more commands | Pass. `old 1` to `old 30`, `full 1` to `full 5` and both commands whole and in order. |
| 2. The same with the rail | Pass, the same. |
| 2. The same with the panel wider (36 to 52 columns) and folded | Pass, the same. |
| 3. 5,000 lines of 150 characters, "open as a terminal", a command typed while the text is being drawn, normal speed | Pass, 4 of 4 with no dialog open (3 more behind a dialog, also right). All 5,000 lines whole; the command printed below the prompt. |
| 3. The same at 6x CPU | Pass, 4 of 4 (whole at about 2.2 to 2.4 s, typed at about 1.1 to 1.2 s). |
| 3. A command typed before any text was drawn | **Lost**, at both speeds (finding 1). |
| 4. Vim started in the panel made shorter (36x8), scrolled, taller to 14 and 15 rows with scrolling between, fold and open | Pass. The rows were consecutive file lines each time, the same before and after the fold. 15 rows is as tall as the panel got. |
| 4. Then "open as a terminal", scrolled both ways, `:q!` | Pass. 183x49, rows consecutive; the shell's lines and prompt whole, a command typed afterwards printed below. |
| 4. The same in a tab: 14 rows, vim, to 32 and 49 rows | Pass. Rows consecutive, the lower rows filled, the shell whole after `:q!`. |
| 5. Stand-in started in the Sidebar Shell, handed over, left with Enter | Pass. "drawn by the program", then the 49 lines, "from before", "resume line" and a prompt; the program saw 183,49. |
| 5. Stand-in in a tab, window made smaller (111x23) and larger (228x60), left | Pass. All lines from before unchanged; the program saw 228,60, the grid. |
| 6. A tab with a full screen made shorter (20 rows) and taller again | As decided on #751: the prompt stays on row 20 of 49, with 29 empty rows below it, and the top row is `full 62`. Nothing lost. Before, the prompt was on the last row. |
| 7. #320: a large growth with the stand-in running | Lower rows blank, but the stand-in draws one line and never redraws, so this says nothing about #320. Vim, which redraws, filled them. |
| 7. #615: a long prompt narrowed (36 to 27 columns), then typing | Still there: each prompt row is cut, and the typed command lands on the third row, `padecho narrow\home\StackAD`. |
| 8. Tab switching | Pass, 3 of 3: the same terminal, 49 rows of text in the first frame, not covered. |
| 8. Scroll position | Pass: held over the switches. |
| 8. Prompt jump and exit marks after a reload | Pass. 31 prompt markers; every jump put a prompt on the top row, ending with "No earlier prompt"; "Exit code 3" sat on `cmd /c exit 3`, and one "Exit code 1" mark was present. |
| 8. The size the program sees | Pass: 183,49 and 228,60, the grid. |
| 8. Administrator tab | Not checked: it needs Windows' prompt. |
| 9. First frame after a covered replay | Pass. The trace's frames show a plain background while covered, then the whole text at full width; no 36-column text in a corner. |
| 9. Forced colors (emulated) | Pass: the tab and the Sidebar Shell are readable, with a visible cursor. |
| 9. Console | Pass: no error or CSP violation; only the issue "A form field element should have an id or name attribute". |

## Findings

1. **Keys typed into the new tab before it has connected are dropped.** After "open as a terminal", a command sent while the tab already had focus and no text never reached the shell (`Get-History` didn't list it). Seen about 115 ms after the press at normal speed (3 of 3) and about 0.7 to 1.0 s at 6x (4 of 4). The likely cause is `PtySocket.send`, which drops a frame while the socket isn't open (`src/lib/api/ptySocket.ts`); the branch doesn't change that function, and it was not run on `main`. Not fixed.
2. **#615 is still there** (check 7). Known, not in this branch's scope.
3. **After "open as a terminal" the live prompt stays wrapped at the panel's 36 columns,** and it sits where it was, with empty rows below it. Seen in the #745 check too.

## Slips in this check

- The New terminal dialog's Enter started a real `claude.exe` (2.1.358) once, in the scratch `CLAUDE_CONFIG_DIR`. It stood at its theme picker, got no input, and its tab was closed within a minute. `claude --version` was unchanged afterwards.
- Three of the normal-speed runs of check 3 were driven while that dialog was open over the window; check 3 was run again without it.

#752 (the Sidebar Shell empty after "open as a terminal") did not show.

## After the check

The 29 processes of the dev app's tree were stopped by PID; no harness was among them. The real `~/.claude/settings.json` kept its modified time (2026-12-28 20:22:19), no `lc-overlap` entry appeared under `~/.claude/projects`, nothing under `~/.codex` changed, and `agy --version` stayed 1.6.4. Screenshots are in the scratch folder.
