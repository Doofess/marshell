# Terminal fault live check (#748, PR #759)

- Date: 2026-12-29, about 18:41 to 18:52 local time.
- Build: `c638a588` (the head of `fix-wide-character-crash-748`) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: the scratch homes `live-check.ps1 start` sets, in the session scratchpad's `lc-748`, with CDP on port 9333, and a scratch `APPDATA`. Every interactive PowerShell ran `Set-PSReadLineOption -HistorySaveStyle SaveNothing` first (by its start command, or typed before anything else); `HistorySavePath` pointed inside the scratch home. Onboarding: every provider skipped. Notifications off through `/v1/settings`. No harness was started.
- Terminals: a `counter` tab (a PowerShell loop, one line a second), the terminal under test, and the Sidebar Shell.
- Data: three node stand-ins written for the check: `wide.js` (redraws wide text up to the right edge, and before each redraw sends `ESC[K`, `x`, a wide character or two letters over the last columns), `rows.js` (long wrapping rows of emoji, joined emoji, CJK) and `stay.js` (answers each key with its size; prints wrapping wide text or U+17D8 on a key; exits 7 on `q`).
- How it was driven: the `webview` MCP server. Terminals were read from the xterm buffers and through `/v1/sessions/{tab}/peek`; keys through `term.input()`, `type_text` and `press_key`. Widths changed by `emulate`, and in single-column steps by narrowing the page's `main` element. Sizes the window can't reach went as resize frames over the terminal's own WebSocket. The token stayed in the page. No desktop input, no administrator terminal.

## Results

| Check | Result |
| --- | --- |
| 1. Wide text at the right edge while the terminal narrows and widens a column at a time, with erases and overwrites of the last columns | Pass. The program saw 33 sizes (88 to 126 columns) on the normal screen and 34 on the alternate screen, 89 redraws each, stepping the `main` element. The earlier runs, narrowed with `emulate` (see Slips) and drawing and erasing at a fixed 126 columns, clamped to the right edge, showed no fault either. No fault line, no console error, the shell answered afterwards. |
| 1. 8 wrapping rows of emoji, joined emoji and CJK | Pass. The core's `peek` and the window's buffer showed the same last rows. |
| 2. Smallest Sidebar Shell, font size 32 | Pass. The smallest reachable is **8 columns by 2 rows** (window 1100x480, sidebar 200 px), and the program there read 8x2. Wrapping lines with emoji and CJK were whole. |
| 2. One row and one column (not reachable in the window) | Pass. 8x1, 1x2, 1x1, 2x1 and 20x1 sent over the Sidebar Shell's own socket, with wrapping wide text and `ESC[K` at each. The program answered every key with that size, and after 8x2 again the shell went on. No fault line. |
| 3. U+17D8 in a terminal of two columns | Pass. Caught: one `WARN` line, "a fault in a terminal's screen at ...\vt100-0.16.2\src\screen.rs:730; the terminal goes on, and later ones there aren't logged", with the tab id and no terminal text. A second U+17D8 logged nothing more. The terminal's socket still got the output, input was answered, resizes to 20x6, 2x6 and 45x9 took, `peek` showed what came after the fault, and the exit came as code 7 ("Exited with code 7."). |
| 3. The other terminals and the core | Pass. The counter's 489 lines were consecutive, longest gap 1.021 s, over the whole check. Core process id 9380 and port 58332 the same from start to end. No `crash.log`. |
| 4. 5000 columns or rows over the WebSocket | Pass. 5000x9, 45x5000, 2001x9, 45x1001 and 65535x65535 changed nothing: the program still read 45x9 and the socket stayed open. |
| 4. A start at that size over the API | Pass. `POST /v1/sessions` at 5000x30 and 80x5000, and a Resume of the exited terminal at 5000x9, answered 400 "A terminal can have at most 2000 columns and 1000 rows."; no terminal appeared and the exited one stayed exited. `POST /v1/shell-panel` at 5000 columns returned the running Sidebar Shell, which stayed 8x2. |
| 5. Open from the New terminal dialog ("Just the shell"), type, fold and open the Sidebar Shell, reload, close an exited and a running terminal | Pass. |
| 5. Open the Sidebar Shell as a terminal | Pass for the new tab, with its lines. The Sidebar Shell was then empty until a reload: #752, filed before, in a file this branch doesn't touch. |
| Console | Pass: no uncaught error and no CSP violation. The only errors were the "400 (Bad Request)" lines from check 4's refused requests. One issue: "A form field element should have an id or name attribute". |

## Findings

1. **#752 showed once** (see check 5). Not from this branch.
2. **A cursor-position answer reached a program as typed input.** A terminal that only the check's own bare socket had attached to (it answers no query) was then shown in the window, and the stand-in received `ESC[6;1R` as keys. This may well be an effect of how the check drove it. Not compared with `140e8d72`, so not known whether older. Not fixed.

## Slips in this check

- The first `wide.js` didn't refresh its size, so its first two runs drew at 126 columns throughout. The runs counted above are the ones after the fix.
- A click on the new Sidebar Shell timed out, so two typed lines went to the focused tab instead; that tab already had `SaveNothing`.

Not checked: real mouse or keyboard input, a real high-contrast theme, administrator terminals.

## After the check

The 29 processes of the dev app's tree were stopped by PID; no harness was among them. The real `~/.claude/settings.json` kept its modified time (2026-12-28 20:22:19), no `lc-748` entry appeared under `~/.claude/projects`, and `agy --version` stayed 1.6.4. Screenshots are in the scratch folder.
