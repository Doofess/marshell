# Sized replay live check (#745)

- Date: 2026-12-29, 10:03 to 10:15 local time.
- Build: `worktree-agent-a9fbb885414b4ba90` at 14b121bd under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). `target\debug\fake-agent.exe` built from the same head.
- Home: the scratch homes `live-check.ps1 start` sets, in the session scratchpad's `lc-745-1`, with CDP on port 9333. Onboarding: all three providers "Skip: use limited status". Notifications were turned off through `/v1/settings`, so no toast reached the desktop.
- Data: commands typed in the terminals. The harness is a stand-in: a script at `lc-745-standin\node_modules\@sourcegraph\amp\cli.js`, run with `node` by its full path, which runs `fake-agent full-screen 20000` and is detected as Amp.
- How it was driven: the `webview` MCP server. Terminals were read from the xterm buffers (`Terminal.prototype` patched in the page). The Sidebar Shell's size followed the emulated viewport: 1600x600 gives 36x8, 1600x900 gives 36x14. Some logpoints in `LiveApp.tsx` for finding 1, and one CPU throttle of 6x for finding 2. No desktop input.

## Results

| Check | Result |
| --- | --- |
| 1. 45 lines and two commands at 36x8, panel taller to 36x14, fold and open | Pass. The terminal was made anew. All 45 lines whole, in order, once; a third command printed below the prompt, and the program saw 36,14. |
| 1. The same, rail and back | Pass. Same, and a further command printed below the prompt. |
| 2. "Open as a terminal" from 36x8 grown to 36x14 | Pass at 183x49, before and after two more commands. |
| 2. From 36x14 | Pass at 183x49, before and after two more commands. |
| 2. From 36x8 | Pass at 183x32, before and after two more commands. |
| 3. Harness started in the panel | Pass. It moved to a tab on its own, showing "drawn by the program" on the alternate screen. After Enter: all 45 lines, both commands, "from before", "resume line" and a new prompt. `echo` typed afterwards printed, and the program saw 183,49. |
| 4. 5,000 lines of 150 characters, then opened as a tab | Pass. All 5,000 rows, L00001 to L05000, in order, L00001 on scrolling to the top. The 36x14 panel itself had held about 2,000. |
| 4. The same after dragging the panel through eight heights | Pass. All 5,000, in order. |
| 4. Timing | Tab up 120 to 145 ms after the press, replay drawing from about 220 to 690 ms, final 183x49 at 711 ms (755 ms after dragging). Longest frame gap 83 ms, longest task 82 ms: no freeze. It does flicker (finding 2). |
| 5. Tab from the New terminal dialog ("Just the shell") | Pass. 183x49, and the program saw 183,49. |
| 5. Tab switching, scroll position, prompt jump | Pass. Ctrl+Shift+PageUp twice went to the first prompt, and the place held over a switch away and back. |
| 5. Reload with a narrowed tab (89x49) | Pass. 80 numbered rows and three wrapped lines right; the program saw 89,49. |
| 5. Reloaded while another tab was shown, then shown | Pass. Made anew at 183x49, content whole, the program saw 183,49. |
| 5. Replayed against lived-through | Pass. A tab narrowed to 89 columns, then reloaded: 96 lines before and after, none different (#615's damage included). |
| 6. Console | Pass: no error or CSP violation of the app's. Only the issue "A form field element should have an id or name attribute". The errors in the session were this check's own logpoints. |

## Findings

1. **"Open as a terminal" often leaves the Sidebar Shell empty.** 5 of 11 presses. The header reads "Sidebar Shell", there is no terminal, and "Move Sidebar Shell to the list" is disabled, until the page is reloaded. The core does hold a new panel shell. Logpoints show the cause: the core's event lists the new tab before the adopt request answers, so the hand-over effect adopts the tab and asks for a new shell; then `openAsSession`'s answer sets `adopted` again and the adopt effect calls `setPanel(null)` a second time, which drops the new shell. `panel` then ends where it started, so the effect that asks for a shell doesn't run again (`src/features/sessions/LiveApp.tsx`, around lines 1703 to 1745). The branch doesn't touch that file, so this looks older than the fix; it was not run on `main`. Fold and open was not tried as a way out. Not fixed.
2. **The new tab shows the replay as it runs.** For about half a second the tab draws 36x14 output in its top left corner, scrolling, then jumps to full size (`17-replay-mid-1.png`, `18-replay-mid-2.png`, taken with the CPU slowed 6x). With little output it is too short to matter. Not fixed.
3. **The live prompt stays broken at the panel's width.** After "open as a terminal", the prompt where the cursor is stays on three lines of 36 columns in the wide tab (`12-long-a.png`). No text is lost. The likely cause is that xterm doesn't reflow the cursor's line. Not compared with a terminal that lived through that widening.

Known and seen: #615 (narrowing a tab, then typing, printed "PS C:\Usersecho narrow"). #750 and #751 were not exercised.

## After the check

The 48 processes of the dev app's tree were stopped by PID. The real `~/.claude/settings.json` kept its modified time (2026-12-28 20:22:19), no `lc-745` entry appeared under `~/.claude/projects`, and `~/.codex` was not written during the check. No real harness was started. Screenshots are in the scratch folder.
