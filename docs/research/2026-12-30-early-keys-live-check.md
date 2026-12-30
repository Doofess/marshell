# Keys typed before a tab is connected live check (#754)

- Date: 2026-12-30, about 13:45 to 14:00 local time (UTC+2; the app's log is in UTC).
- Build: `fix-early-keys-754` at `bbb4af88` under `pnpm tauri dev` on Windows 11 Pro (26300).
- Home: the scratch homes of `live-check.ps1 start` in `C:\dev\livecheck-scratch\early-keys-754`, with CDP on port 9333. `onboarded: true` and `close_to_tray: false` set through `PUT /v1/settings`.
- How it was driven: Node scripts on CDP. Keys were `Input.dispatchKeyEvent`, the wheel `Input.dispatchMouseEvent`, CPU throttling `Emulation.setCPUThrottlingRate`. No desktop input, and nothing brought the window forward.
- Added to the page for the check only, by `Page.addScriptToEvaluateOnNewDocument`: a wrapper round `window.WebSocket` that records each `/v1/pty/` socket's PROCESS frame and input frames (no token), closes a tab's socket and refuses new ones for a set time, and can hold back the frames of new sockets.
- What was not a real key: pastes were a `paste` event made in the page (the owner's clipboard was not touched), and the menu items "Ask Claude Code to review" and the Mode choices were clicked in the page.
- Judged by: a line each command appends to a file, the input frames the window sent, and for Claude Code its theme picker, unsigned.

## Results

| Check | Result |
| --- | --- |
| 1. Early keys, Sidebar Shell moved to the list, CPU 6x | Pass, 9 of 9 counted tries. In all 9, every key (89 to 91, Enter included) came before the PROCESS frame. The command ran once, whole, and the frames went in the typed order. From the terminal taking the keyboard to the frame: 206 to 447 ms. |
| 1. Early keys, new PowerShell tab from the launcher, CPU 6x | Pass, but 6 natural tries prove nothing: the terminal took the keyboard only 6 to 9 ms before the frame (195 to 287 ms after its socket was made), so 0 keys were early. |
| 1. The same with each new socket's frames held back 1 s | Pass, 5 of 5. All 85 keys before the frame, 1.0 to 1.1 s early window, ran once, whole, in order. |
| 2. Short drop (refused 0.5 s, back after about 0.75 s) | Pass, 3 of 3. Typed while down, ran once. |
| 3. Long drop (refused 4 s, back after about 5.2 s) | Pass, 3 of 3. Nothing was sent and nothing ran. A command typed right after the reconnect ran. |
| 4. Wheel as arrows (alternate screen), part of a line before and after | Pass: nothing sent, nothing ran. Connected, the same wheel step sends `ESC [ A`. |
| 4. Wheel as a mouse report (`?1000h`, `?1006h`) | Pass: nothing sent, nothing ran. Connected, it sends `ESC [ < 64 ; 64 ; 22 M`. |
| 4. Paste of several lines in a short drop | Pass: nothing sent, neither the typed line nor the pasted one ran. |
| 4. Paste of one line in a short drop, then Enter | Pass: ran once. |
| 5. Image paste after a typed line and Enter, in a short drop | Pass, 3 of 3. The image's path is at the prompt, not submitted. Nothing typed was sent and the command did not run. |
| 5. Ask agent (Changes menu, "Ask Claude Code to review") after Enter, in a drop of about 1.5 s | Pass. `/review` answered 200, no input frame was sent, and the theme picker did not move on. Control, the same drop without Ask agent: the Enter arrived and Claude Code went on to "Select login method". |
| 6. Restart from the Mode bar while the connection is down | Pass, 3 of 3. Three arrow keys typed for the old process did not move the new picker. The terminal was made anew once (about 100 ms after the click), held the keyboard, and took typing. |
| 6. Restart asked from outside the window (`POST .../restart`) while down | Pass. Keys typed into the old terminal before and after the request reached nobody. At the reconnect the terminal saw the later number, was made anew once, held the keyboard and took typing. |
| 6. Restart from the Mode bar with nothing typed before | Keys typed into the new terminal before it connected arrived (the picker moved two rows). |
| 7. PowerShell tab ended with `exit`, a key pressed there, 3 s, Resume, typing at once | Pass, 3 of 3 (the last two at CPU 6x). All 66 keys were before the frame and the command ran once; the key pressed in the ended terminal did not arrive. |
| 8. Arrows, Backspace, Up and Enter in a connected tab | Pass. |
| 8. Shift+F3 in a connected tab | Pass: `ESC [ 1 ; 2 R` was sent and PSReadLine searched backward. |
| 8. Paste of several lines in a connected tab | Pass: held until Enter, then both ran in order. |
| Console | Pass: no uncaught error, no unhandled rejection, no CSP violation, no `console.error` or `console.warn` seen by the page's own listeners after any script. |

## Findings

1. **After a Restart over typed keys, the new terminal keeps nothing until it connects, however late those keys are typed.** With arrow keys typed into the old terminal and the Restart at once, two more typed into the new terminal 1.5 s and 3.5 s later, still before it connected, were left out. This follows the lead's ruling on #754 ("nothing more is kept until the tab is connected") and `e3fd7015`, where the 2 seconds are counted when the new terminal is made. It took a refused connection to see it. Not a failure.
2. **Keys sent before the new terminal has the keyboard still go nowhere.** A script that typed straight after the click or the launcher's Enter, without waiting for focus, got nothing into the tab (5 of 5, throttled 6x). #754 is about keys typed once the tab has the keyboard.

## Not covered

- An administrator tab, and a paused tab.
- Ask agent from the review sheet, and the other routes that type into a tab.
- Restart with Codex or Antigravity; a signed-in Claude Code.
- A drop close to the 2-second line, a real network or sleep drop, and a connection that is dead but not yet known to be (the known limit).
- An input method's text, Alt+click, and a paste through the system clipboard.
- Three of the first Sidebar Shell tries (3, 5 and 7) are not counted: the script had closed the last tab, the launcher had opened over the button, and no tab was moved.
