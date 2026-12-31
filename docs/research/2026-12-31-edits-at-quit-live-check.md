# Edits at quit live check (#782, #784)

- Date: 2026-12-31, 00:53 to 01:17 local time.
- Build: `fix-lost-edits-782` at `e6f3c0d3` under `pnpm tauri dev` on Windows 11 Pro (26300).
- Home: a scratch `STACKADE_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME` and `STACKADE_CLAUDE_SETTINGS` under `C:\dev\livecheck-scratch\edits-782`, with CDP on port 9333. Onboarding was marked done through `/v1/settings` (no hooks installed), `close_to_tray` off.
- Data: `.txt` files of 2,097,000 bytes, one-page PDFs of 60,293,808 bytes (`l01` to `l03`) and small ones, blank or with one line of text, all in the scratch default folder.
- How it was driven: the check's own CDP scripts (keys and mouse events into the webview). X is a CDP click on the app's own Close button. A separate watcher found the window by the app's PID and polled `IsWindowVisible` and the process about every 2 ms. After each closing the file, the drafts folder and (for PDFs, with pdf.js) the annotations were read on disk, and the next start was asked what it offers. 22 starts. No desktop input, no harness.
- "No shell" means no `pwsh` under the app at X: the one tab was not resumed and the Sidebar Shell's process had been ended until it stayed away (checked as 0 in every PDF, Undo save and plain closing, and before the typing in every text closing).

Times are milliseconds from the X click's dispatch: window hidden / process gone.

## Results

| Check | Result |
| --- | --- |
| 1. 2 MB text, no shell, auto save off, X about 10 ms after the last key | Pass, 5 of 5. File unchanged, a draft with both edits (start and end of file), offered at the next start. X came 14 to 24 ms after the key. Gone +184 to +398 |
| 1. The same, auto save on | Pass, 3 of 3. File has both edits, no draft. Gone +201 to +224 |
| 1. The same, about 300 ms after the last key | Pass, 2 of 2: one with auto save on (307 ms: in the file, no draft, gone +656), one off (312 ms: draft, offered, gone +233) |
| 2. 60 MB PDF, no shell, note, Ctrl+S, X at once | Pass, 3 of 3. The note is in the file, no draft, and the next start showed the note with no message about unsaved notes. Hidden +31, +54, +34; gone +2260, +1981, +2138 |
| 3. X with a new free-text box open and text in it | Pass, 1 of 1. The draft has the text, the next start offers it, the box is 84 x 13 px before and after. Gone +103 |
| 3. X with a saved note opened again and changed | Pass, 1 of 1. File keeps the old text, the draft has the new text with the last key typed right before X, offered at the next start. Gone +55 |
| 3. **X with a comment typed in its popup** | **Fail, 2 of 2.** See finding 1 |
| 4. Save, Undo save, X at once, 2 MB text, auto save off | Pass, 1 of 1. File back to the old text, a draft with the newer text, offered at the next start. Gone +218 |
| 5. "Don't save" on closing a changed tab, then X | Pass, 1 of 1. No draft, the next start shows the file unchanged and not marked unsaved |
| 6. Plain quit, no shell, a clean 2 MB text file and a clean small PDF open | Pass, 1 of 1: hidden +21, gone +53 |
| 6. Plain quit, three shells, the same files open | Pass, 1 of 1: hidden +28, gone +866, none of the 26 processes of the tree left |
| 7. The log never says the edits "did not come in 5 s" | Pass. No such line, no `StackADE:` line, and no warning or error in `mh\logs`. The dev log mirrors the page's console: `Font "Helv" is not available` for PDF notes, and once "StackADE is closing, so it starts no new terminal." after the window was hidden |
| 8. #784: no context ring in the terminal's header | Partly proved. The running header showed no ring, but only for shell tabs, which have no context figure. Calling the running build's `SessionHeader` with `contextPct: 42` renders no `ContextRing`. The sidebar row's own ring was not seen: it needs a Claude tab, and the check starts no harness |
| Console | No uncaught error and no CSP violation from the app. Seen: the dev server's `favicon.ico` 404, the "Helv" warning, the 503 after a quit, and a CORS refusal caused by the check's own attempt to post a stand-in status line from the page |

The quit from the tray was not run (real input). By reading, it takes the same path: `tray.rs` sends "quit" to `crate::quit`, which is what X calls when it quits, and both go through `quit_now`.

## Findings

1. **A comment being typed in a note's popup is lost when the person clicks X.** Comment popup open on a highlight, text typed, X at once. On `c01.pdf` (a first comment) the draft holds the highlight with an empty comment. On `c03.pdf` (a saved "old words" reopened and extended to "old words and new ones") the draft holds "old words". The typed text is in neither the file nor the draft, and was never sent.
   - Control: the same popup closed through the same button by `element.click()`, which fires no `pointerdown`, kept the whole text in the draft (1 of 1).
   - Cause, by reading and the control: `CommentPopup.tsx` ends the popup as a Cancel on any `pointerdown` outside it (`onPointer`, `end("cancel")`), and the title bar's Close button is outside it. The popup has answered before `quit-save` arrives, so its quit hand-over has nothing to do.
   - The title bar button is an ordinary button in the webview, so a real mouse click should do the same. Not tried with a real mouse. Alt+F4, the taskbar and the tray send no `pointerdown` and by the control should keep the text; not tried.
   - With "Keep running in the tray" the same click would cancel the comment too (by reading).
   - Not fixed.
2. **A quit with a large edit and no shell takes longer, behind the hidden window.** A 2 MB text closing ends 0.2 to 0.7 s after X and a 60 MB PDF save about 2 to 2.3 s after. The live check of #777 measured about 30 to 90 ms for these, with the edit lost.
3. **The window hid a little later than before:** +21 to +64 over the counted X clicks, +21 and +28 on the plain quits, against +9 to +14 in the check of #777. These times start before the click is dispatched over CDP, so they are not strictly comparable.

## Not covered

- Real mouse, tray, Alt+F4 and the taskbar.
- The comment popup of a note in a large PDF, and a box being typed in a large PDF (the three "still typing" cases used small PDFs).
- Plain quits were run once each.
- Spoiled runs of the check's own scripts are not counted: two at the first start (nothing was typed), and a few that stopped on a wrong selector before any X.

## Second part, 2026-12-31, 08:33 to 08:36: finding 1 fixed at `b283753b`

Build: this branch with `worktree-agent-af5475ff04e02275b` merged in (app code equal to `b283753b`'s). Same scratch, method and kind of X (a CDP click with its `pointerdown`), no shell, new small PDFs with two lines of text (`c04` to `c07`). 4 starts.

| Check | Result |
| --- | --- |
| A first comment being typed, X at once | Pass, 2 of 2. The draft has the whole text with the last key typed right before X; the next start showed the tab unsaved and the popup with the text. Hidden +68, +60; gone +94, +95 |
| A saved comment reopened and extended, X at once | Pass, 1 of 1. The file keeps "saved words", the draft has the whole new text, offered at the next start. Hidden +60; gone +94 |
| A press on the page while typing | Pass. The popup closed and the note has the text |
| Esc and Cancel | Pass, 1 each. Both dropped what was typed in the popup |
| An untouched popup (a two-line comment, saved), then a press outside | Pass. The tab is not marked unsaved and there is no draft |
| A click on the other note's comment button while typing | Pass. The first note keeps the text and the second's popup opens |
| A click on the other highlight itself while typing | The first note keeps the text and the popup closes. No popup opens for the second: the click was on the highlight, not on its comment button |

The app's log has no "did not come" line. Real mouse, tray, Alt+F4 and the taskbar were again not tried.
