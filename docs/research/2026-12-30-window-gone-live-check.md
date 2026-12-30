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
- "Keep running in the tray": hidden +19, the app and its three tabs stayed. The tray's Quit then ended it.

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

## After the review's fix

Date: 2026-12-30, 20:18 to about 21:45. Head checked: `37e0ce60` (`fix-window-gone-on-x-777`): a quit waits up to 10 s for a save that is under way and takes saves until that wait ends. Scratch homes under `C:\dev\livecheck-scratch\saves-at-quit-777`. Each closing ran on a fresh start (`live-check.ps1 restart`); the window was watched as above, found by PID. Keys and the X click were CDP events. Stand-in files only: a `big.txt` of 2,097,000 bytes (the editor's cap is 2,097,152, `TEXT_CAP`), a small one-page PDF, and a 60,293,808-byte one (the cap for a save with notes is 58 MB, `SAVE_PDF_CAP`).

| # | Check | Result |
| --- | --- | --- |
| 1 | 2 MB text, auto save on, X right after the last key, Sidebar Shell and two PowerShell tabs | Pass, 5 of 5 |
| 1 | The same with no shell | **Fail**, 5 of 5: the edit is gone |
| 2 | The same, auto save off, with shells | Pass, 2 of 2 |
| 3 | PDF note, Ctrl+S, then X, with shells | Pass, 12 of 12 |
| 3 | The same with no shell (only counted) | Small: in the file 6 of 6. Large: file untouched 6 of 6; at 0 ms no draft either, 3 of 3 |
| 4 | Plain quit with four shells | Pass, 5 of 5 |
| 5 | A core restarted inside the app | Not run: no way a person can do it |

### 1. A big text file, auto save on

An edit at the start (Ctrl+Home, type) and at the end (Ctrl+End, type), then X in the same millisecond or 1 ms after the last key.

- **With shells:** 5 of 5 the file was wholly the new text (hash), with no draft left. Hidden +21 to +26, gone +606 to +915, nothing of the tree left.
- **With no shell** (the three tabs not resumed, the Sidebar Shell's process ended until it stopped coming back): 5 of 5 the file was wholly the old text **and there was no draft**. Gone +38 to +45. The next start opened the file without the edit (checked after the fifth) and said nothing. No run left a mix or a cut file.
- **Steps:** auto save on; no terminal running; open a text file of about 2 MB in the side pane; type at its start and its end; click X at once.
- **How long after the last key it is still lost**, one run each: 109 ms lost, 310 ms lost, 620 ms lost once (no draft) and kept once (draft), 714 ms kept (draft), 1020 ms new text plus draft, 1508 ms new text. A draft is put 400 ms after the last change and took about 120 ms to be answered for this file.
- **A small file** (32 bytes) with no shell, X at once: new text and a draft, 2 of 2.
- **Cause, not proven:** with no terminal to end, the app is gone about 20 ms after the window hides, so the page's save and draft have not reached the core. The wait added for #777 covers only writes already under way. Not compared with an older head.

### 2. Auto save off

With shells, X 0 to 1 ms after the last key, twice: the file untouched, a draft holding exactly the new text. After the first, the next start showed both edits.

### 3. A PDF with a finished note

A free text note, Esc, then 200 ms later Ctrl+S, with no draft on disk yet.

| PDF | X after Ctrl+S | Shells | Note in the file | Draft left | Window hidden, gone |
| --- | --- | --- | --- | --- | --- |
| small | 0 ms | open | 3 of 3 | none | +24 to +25, +661 to +755 |
| small | about 108 ms | open | 3 of 3 | none | +17 to +21, +675 to +694 |
| large | 0 ms | open | 3 of 3 | yes, with the note | +22 to +158, +1803 to +1843 |
| large | about 108 ms | open | 3 of 3 | yes, with the note | +51 to +57, +1677 to +1705 |

With the large PDF the next start showed the note and said "large.pdf changed on disk. Your notes aren't saved." with "Save as a copy", "Reload" and "Overwrite", although the file holds the note (checked once). The draft is not dropped because the page is gone before the save is answered.

With no shell, where the save may arrive after the app is gone (known):

| PDF | X after Ctrl+S | Note in the file | Else | Window hidden, gone |
| --- | --- | --- | --- | --- |
| small | 0 ms | 3 of 3 | | +22 to +26, +40 to +44 |
| small | about 108 ms | 3 of 3 | | +19 to +21, +26 to +29 |
| large | 0 ms | 0 of 3 | no draft: **the note is gone**, 3 of 3 | +36 to +41, +47 to +56 |
| large | about 105 ms | 0 of 3 | a draft with the note, 3 of 3; the next start showed it as unsaved (checked once) | +58 to +77, +69 to +88 |

### 4. A plain quit

Four shells, nothing to save:

| Run | Window hidden | Process gone |
| --- | --- | --- |
| 1 | +10 | +873 |
| 2 | +11 | +821 |
| 3 | +14 | +819 |
| 4 | +14 | +862 |
| 5 | +10 | +818 |

This morning: +9 to +14 and +799 to +955. Nothing of the tree left. No System 26 and no Application 1000 or 1002 event in the whole check, and no warning or error in the app's log.

### 5. A restarted core

`Supervisor` starts a new core only when the server task has stopped. The app has no command, menu entry or button that does that, so there was nothing to run.

### Not covered and side notes

- Real mouse, tray and Alt+F4: no desktop input. The installed StackADE was not touched.
- The dev window took the foreground when it started (seen with `GetForegroundWindow`); the check did nothing to bring it there.
- A few runs were spoiled by the check's own scripts (the wrong file's tab, no note made, the close click broken by a logging hook, two loops run at once) and are not counted.

### `main` beside this branch

Run later the same day, 21:30 to about 23:00, to decide #778. `main` is `46b7b1fa`, before all of #777; the branch is `37e0ce60`. Same PC, scripts and files. Each cell counts closings as new text / old file with a draft / old file and no draft. The gap is from the last key to X.

| Setup | `main` | Branch |
| --- | --- | --- |
| No shell, auto save on, about 10 ms | 0 / 0 / 5 | 0 / 0 / 5 |
| No shell, auto save on, about 310 ms | 0 / 0 / 5 | 0 / 0 / 5 |
| No shell, auto save on, about 620 ms | 0 / 5 / 0 | 0 / 4 / 1 |
| Sidebar Shell and two PowerShell tabs, auto save on, about 10 ms | 0 / 4 / 1 | 5 / 0 / 0 |
| No shell, auto save off, about 10 ms | 0 / 0 / 3 | 0 / 0 / 3 |
| No shell, 58 MiB PDF, Ctrl+S then X at once: note in file / draft only / lost | 0 / 0 / 3 | 0 / 0 / 3 |

`main` loses the same edit: with no shell open, #777 neither caused the loss nor fixed it. With shells open, `main` also lost it once in five, and the branch's five all saved (see the focus note below). After a closing on `main` the window left the screen only about 500 ms after X with shells open, and about 20 to 70 ms after X without.

### Where the edit goes, with no shell (branch)

**Measured.** Twelve closings were traced, with the page's `/v1` requests (CDP), its `fetch` calls and draft serialising, and a watcher on the drafts folder and the file. From the X click to the end of the process (31 to 58 ms) there was no draft serialising, no `fetch` call, no request and no write: only the focused element losing focus and the window hiding. So the page never sent the draft or the save, and the core had nothing to get. The app's log had no warning or error. No `visibilitychange` showed in any trace.

**Traced with shells, where the process lives longer.** In the one closing that had the window in the foreground, the draft's `fetch` came 35 ms after X, the save's `fetch` 62 ms, the save's request 88 ms, and the file was written at 237 ms. In three others (two without the foreground, one not recorded) no save was sent at all: only the draft, from its 400 ms timer, about 405 to 425 ms after X, and the old file with that draft was what remained. At 620 ms after the last key the draft had already gone out before X (traced once).

**Read in the code.** `quit_now` (`src-tauri/src/main.rs`) hides the window, closes the browser pages and calls `app.exit(0)`; `RunEvent::Exit` then runs the core's shutdown, which waits for writes that have already started. Nothing waits for the page. The page sends on the window's `blur`, on `visibilitychange` to hidden, and on its timers (400 ms draft, 1000 ms auto save): `TextTab.tsx` and `useEditorFile.ts`.

**Inferred, not measured.** A real click on X focuses the window first, so the hide should give the page its `blur`. In the traced closing with shells that `fetch` came later (35 and 62 ms) than most no-shell processes lived, so a focused window would probably lose the edit too. No no-shell closing with the foreground was traced: none of the starts had it, and the check never brings the window forward.

**Focus note.** Whether a closing with shells open ends with the new file or with the old one and a draft seems to depend on the window having had the foreground. It was not recorded for the two rows of five above, on either head.

The base was checked out as a temporary local branch, `lc-base-46b7b1fa`, since the git guard refuses a detached checkout. The guard also refuses deleting it, so it is left for the lead.
