# Live check of #777: the window goes at once on a quit

Date: 2026-12-30. Head checked: `5f1f387f` (`fix-window-gone-on-x-777`), compared with `baf2bf51`. Windows 11 Pro 26300, `pnpm tauri dev`, scratch homes under `C:\dev\livecheck-scratch\window-gone-777`. Visibility was asked of Windows (`IsWindowVisible` on the app's own window, found by PID, polled every 5 to 8 ms). Times are milliseconds after the quit was asked.

## Results

| # | Check | Result |
| --- | --- | --- |
| 1 | X with the Sidebar Shell and three PowerShell tabs, five closings | Pass |
| 2 | "Quit when I close" and the tray's Quit | Pass |
| 3 | Close dialog, Keep running in the tray | Pass. "A push is running" not covered |
| 4 | It doesn't come back while it quits; cookies gone | Pass for the closing window. A second start while the terminals end opens a new StackADE (same on `baf2bf51`) |
| 5 | Next start's size and place | Pass for normal, maximised, minimised. Fail for maximised then minimised (same on `baf2bf51`) |
| 6 | An unsaved edit, auto save on and off | Pass, nothing lost |
| 7 | No banner while quitting | Pass |
| 8 | Console | Pass |

### 1. X with shells open

| Run | Window hidden | Process gone |
| --- | --- | --- |
| 1 | +10 | +803 |
| 2 | +11 | +955 |
| 3 | +9 | +948 |
| 4 | +9 | +831 |
| 5 | +14 | +799 |

Each run: none of the 28 processes of the tree left, no new shell, no System 26 or Application 1000/1002 event. "The shell didn't start." reached the page in four runs, 250 to 610 ms after the click, always on a hidden window. The page's request for a Sidebar Shell got 503 "StackADE is closing, so it starts no new terminal."

### 2. The other ways to quit

- "Quit when I close": hidden +19, gone +1299, nothing left, `close_to_tray` saved as false.
- Tray Quit, with no desktop input (`set_tray` with only "quit", then `WM_COMMAND` to the app's own tray window): from a visible window hidden +535 from a mark taken before the posting script started, posted +563, gone +1380. From a window already in the tray: never shown, gone +1231.

### 3. Questions

- With no saved choice, X showed the close dialog in a window that stayed visible for 40 s; Escape closed it.
- "Keep running in the tray": hidden +19, the app and its three terminals stayed. The tray's Quit then ended it.

### 4. A second start while it quits

Cookies on "Keep until quit", a Browser tab on a loopback page that had set a one-day cookie. A second copy of the same exe was started with the same scratch homes.

- At the click (cookies being cleared): it exited 33 ms after its start. The window stayed hidden, nothing new showed, the app was gone at +1426. **The person gets nothing.**
- 600 ms after the click (terminals ending): it became a whole new StackADE, visible and in front at +649, with its own core, the restored tabs and a new Sidebar Shell. The first process was gone at +1603, so both ran for about a second on the same home. Closing the second with X quit it cleanly.
- `baf2bf51`, 600 ms: the same, visible at +652, first gone at +1495. The single-instance lock is let go before the terminals are ended, before and after this change. With the window now gone at once, a person has more reason to start it again in that moment.
- Cookies: the profile's `Cookies` table was empty after the quit, and the next start's request carried no cookie.

### 5. The next start

- Normal (182,182, 1216 x 789 outer), maximised, and minimised from normal: the next window was visible with the same state and place.
- Maximised, then minimised, then quit: the next window is **not maximised**, at -8,-8 with 1216 x 789, its top left off the screen. Saved `.window-state.json`: `width 1200, height 780, x -8, y -8, prev_x 182, prev_y 182, maximized false`. Steps: Maximize, Minimize, close the minimised window, start again. Twice on `5f1f387f` and once on `baf2bf51` with the same saved file, so this change did not cause it.

### 6. An unsaved edit

Text typed in the side pane's editor, then X 4 to 9 ms later.

| Head | Auto save | On disk after the quit | Draft | Next start |
| --- | --- | --- | --- | --- |
| `5f1f387f` | on (2 runs) | yes | none | the text |
| `5f1f387f` | off (5 runs) | no | yes | the text, unsaved |
| `baf2bf51` | on (1 run) | no | yes | the text, then auto save wrote it and dropped the draft |
| `baf2bf51` | off (1 run) | no | yes | not reopened |

The difference the builder expected is there: with auto save on, the file is now written during the quit, where the base kept a draft until the next start.

### 7. No banner

A stand-in `AskUserQuestion` through `/v1/hook` on an unselected Claude tab, held over 60 s with the window in front.

- `5f1f387f`, two runs (one "Quit when I close", one X): no toast event for the dev build's app id.
- `baf2bf51`, X: no toast either, since its window keeps the focus until it is destroyed.
- Detector: on `baf2bf51` the same held question, then Minimize, gave a toast within a second (events 2416, 2418, 3052, 3153 in `PushNotification-Platform/Operational`).

### 8. Console

No uncaught error and no CSP violation in what the check's CDP connections recorded. Seen: the dev server's `favicon.ico` 404, and the 503 with its warning from item 1, only after the window was hidden.

## Not covered

- "A push is running": a push needs a GitHub origin and a signed-in `gh`. A stand-in `gh.exe` would be a test binary named like a real CLI (`SCOPE.md`), and the real one would have used the owner's account.
- The real tray menu, and Alt+F4: no desktop input.
- The installed build: dev build only. The second start of item 4 loaded its page from the dev server before that server ended.
- Whether the two overlapping instances of item 4 can lose each other's saved layout.
