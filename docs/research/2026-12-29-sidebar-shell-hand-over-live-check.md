# Sidebar Shell hand-over live check (#752, PR #761)

- Date: 2026-12-29, about 20:06 to 20:18 local time.
- Build: `071323ed` under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). For the failing check, `038b5a4a` in the same running app, by switching the worktree (four `src/` files differ) and reloading the page.
- Home: the scratch homes `live-check.ps1 start` sets, in the session scratchpad's `lc-752`, with CDP on port 9333, and a scratch `APPDATA`. A scratch PowerShell profile set `Set-PSReadLineOption -HistorySaveStyle SaveNothing`; the Sidebar Shell reported `SaveNothing`, a history path inside the scratch home, and that profile. Onboarding: every provider skipped. Notifications off through `/v1/settings`. No harness was started.
- How it was driven: the `webview` MCP server. A page script pressed the button (`click()`), watched the list and the panel with a `MutationObserver`, wrapped `fetch` for the adopt request only (to time its answer, delay it, or never answer), and typed into each new shell through its xterm (`input()`), waiting for output that only running the command prints. It waited for the prompt before typing (#754). Times are from the page. No desktop input.

## Results

| Check | Result |
| --- | --- |
| 1. 25 presses, each once the button is enabled again | Pass, 0 failures. Each press added one terminal, selected it, and left the Sidebar Shell with "PowerShell 7", a prompt that ran the command, and an enabled button. Both orders came up: the event first in 8, the answer first in 17. |
| 1. 25 more presses with over 70 terminals open, after the old code | Pass, 0 failures. Event first in 9, answer first in 16. |
| 1. The old order (answer after the new shell), by a 1.5 s delay on the answer | Pass, 10 of 10. It did not come up by itself. In five the panel was checked after the late answer and a command ran again; five more were pressed without waiting for the answers, then all landed and the panel worked. |
| 1. One answer that never comes | Pass. The hand-over happened from the event, and the next shell's button moved it too. |
| 1. The same on `038b5a4a` | It fails, so the check can fail. With natural timing the 8th press left the panel reading "Sidebar Shell", with no terminal and the button disabled. A reload brought a shell back. Ten presses with the 1.5 s delay did not empty it on that code. |
| 2. Two presses quickly one after the other | **Fail on the message.** One terminal moved, or two in order, and the panel was never empty. But a second press that landed after the first answer and before the list showed the new tab sent a second request, got 404, and announced "Couldn't move the shell to the list.", though the shell had moved. Seen in 1 of 7 spaced pairs with few terminals and 3 of 10 with about 55. The message is in the screen-reader announcer. `038b5a4a` does the same (1 of 5 pairs). A CDP double click sent one request and no message. |
| 3. Reload right after a press | Pass. `click()` and `location.reload()` in one call: the terminal had moved, and the Sidebar Shell came back with a shell that ran a command. The new tab was not selected, which the PR names as a known limit. |
| 4. `exit` in the Sidebar Shell | Pass, twice: a new shell in about 0.2 s, the list unchanged. |
| 5. Fold right after a press and open again | Pass: at once, at once with a 1.5 s late answer, and after 2 s folded. |
| 6. Go to another terminal right after a press | Pass for the late answer: gone elsewhere after the new row showed, the selection stayed there when the answer came 1.5 s later. Gone elsewhere **before** the row showed (the first 0.3 s here, with about 70 terminals), the selection went to the new tab when the list showed it, not when the answer came. |
| 7. Shell processes under the app | Pass: 75 terminals, 76 `pwsh.exe`; at the end 123 terminals, 124 `pwsh.exe`. |
| 8. Console | Nothing seen that `038b5a4a` doesn't do. No CSP violation. Point 2's 404 and its "Could not open the shell as a session" warning; "A form field element should have an id or name attribute"; Tauri callback and IPC warnings around reloads; and, with dozens of terminals, "Too many active WebGL contexts" and "object does not belong to this context" (finding 3). |

## Findings

1. **A quick second press can announce "Couldn't move the shell to the list." after a successful move.** The button stays enabled with the old shell between the answer and the list showing the new tab, and the request guard is already cleared. Also on `038b5a4a`. Not fixed.
2. **The press can still take the person to the new tab after they left,** when they leave before the list shows it. The hand-over selects the tab it takes. Not fixed; no late answer is involved.
3. **WebGL context warnings with many terminals.** Seen on both commits. It may be an effect of the page script holding every terminal it saw. Not looked into.

## Slips in this check

- The check's script once cleared the announcer's text, which broke React's tree ("removeChild" error). The page was reloaded, and that double click was run again.
- The first press typed before the new shell's prompt and the input was lost (#754); the script then waited for the prompt.
- The git guard refused `git checkout` and `git switch --detach`, so the old code was run on a temporary branch made with `git switch -c`.

Not checked: real mouse or keyboard input, a real high-contrast theme, a screen reader.

## After the check

The 268 processes of the dev app's tree were stopped by PID (root 36212); no harness was among them. The real `~/.claude/settings.json` kept its modified time, no `lc-752` entry appeared under `~/.claude/projects`, and `agy --version` stayed 1.6.4. The owner's real PowerShell history file grew by 204 bytes between the start and the end. The check's shells saved nothing, and no scratch history file appeared, so it is most likely the owner's own use; the file was not opened.

## Second check, after the fix round (2026-12-29, about 20:22 to 20:40)

- Build: `348b5857` (fix `356b2a58`) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: the scratch homes `live-check.ps1 start` sets, in the scratchpad's `lc-752-2`, a scratch `APPDATA`, and a scratch PowerShell profile with `HistorySaveStyle SaveNothing` (the Sidebar Shell reported it). Onboarding skipped, notifications paused. No real harness.
- How it was driven: the `webview` MCP server. The page was reloaded with a script that wraps `WebSocket` (to read terminal output, type, and hold back the events or terminal sockets) and `fetch` (to record the adopt answers, or block the request). The stand-in harness was a `node` script at Amp's package path (`node_modules\@ampcode\cli\dist\main.js`), which the core takes for Amp and moves to the list. A loopback server counted the loads of each page opened with `stade open` in the Sidebar Shell. No desktop input.

| Check | Result |
| --- | --- |
| 1. Two quick presses | Pass, 0 messages. 50 double presses, each adding one terminal, selected, with a working Sidebar Shell. 19 of them sent a second request that got 404: 9 of 30 by timing alone, and 10 of 10 with the events held back. |
| 2. A harness moves the shell at the press: tab selected, side pane tabs along, Sidebar Shell works, nothing announced | Pass, 10 of 10 with the events held 400 ms (404 each time), and 5 more with the hold from 0 to 2000 ms. The order did not come by itself in 6 tries: the list was there before the press could be made. |
| 2. The same: an open browser page isn't loaded again | **Fail when the list's event is late** (finding 4): the page loaded twice more in 10 of 10 (400 ms), and in the 100 ms and 2000 ms runs. It loaded once only with the event released at 0 or 30 ms, and once without a press. |
| 3. A press that really fails (request blocked) | Pass, 4 of 4: "Couldn't move the shell to the list." once, 3.03 s after the failure, no terminal added, the same Sidebar Shell working. |
| 4. The shell had really ended at the 404 (`exit` with its terminal socket held) | Pass, 5 of 5: a new working shell, and a later press moved it (200). "Couldn't move the shell to the list." followed at 3.0 s in the 4 runs where the watcher could see it; in the first it could not (same words as the message before). |
| 5. 10 ordinary presses | Pass: 10 moved and selected, a working new shell each time, the moved shell working. In 9 the side pane's page was open before the press, came along and loaded once; in the first it was added unselected and not counted. |
| 6. Console | Pass: nothing new in kind. The 404 and its "Could not open the shell as a session" warning, the blocked request's `TypeError` warning, the form field issue and the WebGL context warnings. No CSP violation. |

### Finding

4. **A Sidebar Shell's open page is loaded twice more when the new shell starts before the list shows the moved one.** After a press gets 404, the panel asks for a new shell, which took about 75 to 90 ms here. `shellPagesId` (`src/features/sessions/handOff.ts`) then answers with the new shell's id, although the old shell is still waited for, so the Sidebar Shell's page is loaded under that key, and again at the hand-over. It needs a list event more than about that late after the 404; here that was forced by holding the events, and the core normally sends the list first. Not fixed.

Free commit memory fell to 2.4 GB with 76 terminals open; they were closed, and it was 5.6 GB or more for the rest. The 55 processes of the dev app's tree (root 42452) and the page server were stopped by PID. The real `~/.claude/settings.json`, the owner's PowerShell history file and `agy --version` (1.6.4) did not change. The installed StackADE (PID 19000) was not touched.

## Third check, after the reload fix (2026-12-29, about 20:43 to 20:53)

- Build: `ccfbe2ca` (fix `d97d245c`), otherwise set up and driven as the second check, in the scratchpad's `lc-752-2b`.
- The page server counted each page's loads and recorded what each document reported (its visibility and a form field). The page's own script filled the field on its first load only, so a reload would show it empty.

| Check | Result |
| --- | --- |
| 1. Point 2 with the list held 100, 400 and 2000 ms after the 404 | Pass, 9 of 9 and one more at 100 ms: one load each, the form text kept, the new tab selected with its side pane tab, the Sidebar Shell working, nothing said but the tab's name. The page stayed visible in 9; in the first run of the app it reported itself hidden from its first load, before the press, to the end. That did not come again, also not with the Browser panel closed when the page was opened. |
| 2. A second page opened from the new Sidebar Shell during the hold | Pass, 2 of 2: its tab was clicked while the list was still held, it moved with the tab behind the first, and each page loaded once. Only the `sessions` frames were held, so that the open request got through. Holds of about 1.8 s. |
| 3. A shell that had really ended, with a page open | Pass, 3 of 3 (one with the events held): the page stayed with the Sidebar Shell with 1 load when the old shell was given up, and a later press took it along with no load. "Couldn't move the shell to the list." was said once each time. |
| 4. A press on the new shell while the list was still held for the old one | Pass, 2 of 2 (404, then 200): two tabs in order, the second selected, the page on the first with 1 load and its form text, a working Sidebar Shell. |
| 5. Regression | Pass: 5 of 5 ordinary presses with a page open (1 load, text kept); 5 of 5 double presses (one tab each, no message; the 2 with events held got 404 on the second); 1 blocked request, "couldn't" said once, 3.03 s after it. |
| Console | Pass: the same kinds as before, without the WebGL warnings. |

The 28 processes of the dev app's tree (root 31184) and the page server were stopped by PID. The real `~/.claude/settings.json`, the owner's PowerShell history file and `agy --version` (1.6.4) did not change, and the installed StackADE (PID 19000) was not touched.
