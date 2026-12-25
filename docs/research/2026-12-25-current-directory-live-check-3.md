# Live check 3: the font picker, Ctrl+V, recent files and the window without the Doctor (#400)

## Correction to live check 2, finding 1 (2026-12-25)

Live check 2 set "Allow Marshell to Input" from the page's console, not through the Settings switch. That left the window's own copy of the switch off, and this caused finding 1's "nothing asks again (watched 20 s)". This comes from the lead's checklist for this run; this run did not reproduce it, because checks 1 and 2 were not reached. The second note is not edited.

## The run

- Date: 2026-12-25, from about 13:17 local.
- Build: `current-directory-400` at `9af885c6`, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch folder (`<scratch>` below), with a short `CODEX_HOME` under `%TEMP%` (`<cx>`). No sign-in was copied and nothing was signed in to. Claude Code 2.1.358 (a dummy API key and an unreachable base URL, so it reaches its composer), Codex 0.174.0 (a model provider at an unreachable loopback port), Antigravity CLI 1.6.4 (not launched).
- How it was driven: the webview over CDP. Some presses were DOM clicks, the rest `press_key`. Settings were read and written through the core's API from the page only to reopen onboarding (check 14). The dev window was never brought to the front.
- Stopped after the first four checks, at the turn budget. Checks 1 to 9, 13 and the restart half of 10 are left for a second run. "Allow Marshell to Input" was not touched.

## Results

| Check | Result |
|---|---|
| 10 font picker | pass as far as run; persistence over a restart and a new tab not run |
| 11 Ctrl+V, text and image | pass |
| 11 Ctrl+Shift+V does nothing | pass in PowerShell, Claude Code and Codex; the Sidebar Shell not run |
| 11 Ctrl+V, several lines, Claude Code and Codex | pass |
| 11 Ctrl+V, several lines, PowerShell and Sidebar Shell | **fail** as the checklist reads ("no Enter"); for the owner to judge (finding 1) |
| 12 recent files that are gone | pass; a locked file in the + menu not run |
| 14 menus and palette offer no Doctor | pass |
| 14 onboarding card | pass for a read-only file; **fail** for a file that does not parse (finding 3); a file that cannot be opened not run |
| 14 Instructions differences, apply, undo | pass; the toast's look not compared |
| 1 to 9, 13 | not run |

## 10. The font picker

Renderer: WebGL. Shots are in `<scratch>`; `fonts-side-by-side.png` shows the choices one above the other, same text and scale.

- All four choices are drawn. Pixels that differ in the same crop: JetBrains Mono against Cascadia Mono 12022, against Atkinson Hyperlegible Mono 7635, against Consolas 10652; Cascadia against Atkinson 13095. The zeros differ in shape. Cells at 13 px: JetBrains 7x17, Cascadia 7x15, Atkinson 8x17.
- **Match my terminal** resolves to the bundled JetBrains Mono in the scratch app, which has no Windows Terminal settings ("No Windows Terminal settings found."). The owner's real Windows Terminal settings (only the `face` field was read) name `JetBrainsMono Nerd Font`, which is installed. With a scratch Windows Terminal file naming it, the terminal's shot is identical to the bundled JetBrains Mono one, 0 pixels apart. So on the owner's PC, switching between Match and JetBrains Mono changes nothing to see.
- A made-up name, `No Such Font 9000`: the terminal draws JetBrains Mono, the live region says "Terminal font: No Such Font 9000", and nothing says the font is not there.
- A pick applies at once, in the shown tab, a background tab, the Sidebar Shell and Peek, and is announced. An empty name picks nothing and the saved name returns to the field. Size 13 to 20 and back keeps the font and the terminal is not clipped. The window size sent agrees with the grid. Scrolled-up text has no stale glyphs after a change.
- Arrow keys change the font at each step. ArrowDown onto "Another font…" moves focus into the "Font family" field.
- History recordings: not run (none without a sign-in).
- Seen, not tied to the font: after a grid resize, lines already printed in the Sidebar Shell (once the main tab's prompt) were left garbled or repeated; after a page reload the main tab's replayed scrollback was garbled once until the next refit. Not compared with `main`.
- `<scratch>\mh\settings.json` held the picked font and size at the end.

## 11. Ctrl+V

The clipboard was put back after each step. Times are from the key to the text on screen.

| Tab | Text | Several lines | Image | Ctrl+Shift+V |
|---|---|---|---|---|
| PowerShell | 30 ms | arrived whole | 65 ms, the attachment's quoted path | nothing |
| Sidebar Shell | 34 ms | 24 ms to the first line | 53 ms, the path | not tried |
| Claude Code | 32 ms | 21 ms | 64 ms, shown as `[Image #1]` | nothing |
| Codex | 97 ms | 109 ms | 229 ms, shown as `[Image #1]` | nothing |

Each text arrived once, with no `^V`, warning or dialog. An image's arrival was announced ("Added the image to <tab>.").

## 12. Recent files that are gone

A deleted file left both the empty Files panel and the + menu, and came back when restored. With focus on the middle row, deleting it moved focus to the next row; with all gone, focus was on "Go to file…". In the open + menu, focus stayed in the menu (on the next item) and the menu stayed inside the window. A file held open with no sharing stayed listed in the empty panel; the + menu was not opened while it was locked.

## 14. The window without the Doctor

- The Marshell menu and the sidebar menu hold Settings, History, Instructions, Departures. The palette finds nothing for "doctor". No file under `src/features/tray` mentions it, and the sidebar footer holds only Menu.
- Onboarding with `<cx>\hooks.json` read-only: the Codex card says "The file is read-only. Marshell leaves it alone. Fix the file, then set it up in Settings > Agents, or skip."
- Instructions: one project doc made three copies to write. Review showed each difference, Apply wrote them ("Copies updated.", Undo), Undo removed them ("Put back."). A copy edited by hand was not tried. The sheet was shot in dark, light and forced colors (`sheet-dark.png`, `sheet-light.png`, `sheet-forced.png`) and reads in all three. The notice after Apply was not compared with other toasts.

## Findings

1. **Several pasted lines run in PowerShell** (11). Steps: in a PowerShell tab or the Sidebar Shell, copy three lines, press Ctrl+V. Marshell sends `first\rsecond\rthird` (pwsh had bracketed paste off), so the first two lines run at once and the third waits. Marshell adds no Enter of its own after the last line. Claude Code and Codex get a bracketed paste and run nothing. How `main`, the old Ctrl+V or Windows Terminal handle the same paste was not tried.
2. **A font name that does not exist is accepted silently** (10). Steps: Settings > Terminal, "Another font…", type `No Such Font 9000`, Enter.
3. **A file that does not parse gets no "Fix the file" card** (14). With `hooks.json` holding `{ not json` when onboarding opens, Detected says "Its settings file does not parse (line 1), so Marshell will not edit it." and there is no consent card; with nothing else to set up, Continue ended onboarding at once. Broken between Detected and Continue, the card shows the error in red with its switches and no "Fix the file, then set it up…" sentence. Not compared with `main`.

## Console

No CSP or uncaught error seen; the last listing covers only the last three navigations. 404 lines showed during check 12 (also while the three files existed and one was locked) and one 422 from the broken-file preview.

## Outside the scratch

`~/.claude/settings.json`'s modified time is unchanged, the PowerShell history file was last written before the app started, and `agy --version` stayed 1.6.4. All 33 recorded processes were stopped, the check's own Claude Code and Codex among them.

## Second half

Run 2026-12-25 from about 13:40 local, on `current-directory-400` at `37a05029`, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300), in a new scratch folder with its own short `CODEX_HOME`. Claude Code got a dummy key and an unreachable base URL, seeded into the scratch `CLAUDE_CONFIG_DIR`. "Allow Marshell to Input" was turned on by a click on its switch in Settings and read "On". Tabs were made through the core's API from the page. Keys went to tabs off screen through a terminal socket of the check's own. Resume presses were DOM clicks; menu presses a synthesized `contextmenu` event and a click on the item.

Partway through, the owner decided that Resume goes from a live tab (harness exited, shell still running), with its menu and palette entries and the "Allow Marshell to Input" switch. The rows about a live tab are kept only as a record of what was seen.

### Part 1: a menu's Resume, and a refusal that clears by itself

| Check | Result |
|---|---|
| 7 menu Resume on a live bar never shown, no note (PowerShell) | pass: tab shown, nothing started, toast "Press Resume to run what the bar shows.", then the same said once; the next menu press typed the command |
| 7 with a note (Command Prompt) | pass: toast, the sentence, then the note said once; a second menu Resume 700 ms after the first said the note and started nothing; the third restarted |
| 13 another tab's Files panel expanded | pass: tab shown, toast, said once, nothing started |
| 13 viewport 960 px, Files over the terminals | pass, the same, and the pane closed |
| 13 refused bar rechecked from the palette, 960 px, a browser page in the pane (`127.0.0.1:9`) | pass: the pane hidden (said), toast, the sentence, then the note, nothing started |
| 9 and "Also for item 9", Command Prompt, note | pass: press during `ping` gave the toast "A program runs in the terminal."; at the next prompt the plan came back and the note was said once |
| 9 PowerShell, no note | **fail** (finding 4), twice |

### Part 2: Git Bash, Command Prompt and several commands at once

During part of this the page was 144 px wide, which no step of the check did (most likely the window was minimized or resized at the PC), so from then on its size was fixed at 1200x780 by CDP emulation.

| Check | Result |
|---|---|
| 1 ten Enters at a Git Bash prompt | pass: ten prompt numbers (15 to 24), ten plan requests, all 200 in about 40 ms; the bar never changed, nothing said |
| 2 five harness exits, Git Bash tab selected | pass (no expected answer): each came up "Checking what Resume will run." then the plan within 0.1 s, never refused |
| 3 150-line `ping` batch, echo on, two runs | pass: 17 and 19 plan requests (answered 200 and 409), 0 changes to the bar, nothing said, right plan at the end |
| 4 Git Bash, `ping -n 30` | pass: bar unchanged while it ran; a press read "The shell isn't at its prompt." and started nothing |
| 4 Command Prompt | pass with a batch of one `ping -n 30` line, echo on: refused bar 0.6 s after the prompt's ask, "A program runs in the terminal." said once 16 s after it, then the note at the end. A `ping` typed by hand asks nothing while it runs, so shows no refusal |
| 5 three `ping -n 5` lines into PowerShell, switch away, return in the second | **not as the checklist reads** (finding 5): the plan stayed and Resume stayed enabled. The lines went as terminal input, not a paste |

### Part 3: the echo batch, and stopped tabs

| Check | Result |
|---|---|
| 6 400-line `echo` batch in Command Prompt, three runs, then once after the History shortcut (that History was open was not confirmed) and once with Files open | pass: no "Maximum update depth exceeded" (the console holds only 409 resource lines); tab switch and palette still answered |
| 8 PowerShell at a new prompt (live tab, record only) | pass: one ask, the plan kept |
| 8 a stopped tab resumes in one press from its row's menu | pass: a tab whose shell had ended, and three "Ended last time" tabs after an app restart (two Claude Code, one Git Bash) |
| 8 "Check again" on a stopped tab's refused bar | pass: with the folder gone Resume read "Its directory no longer exists: ..."; with it back, "Check again" gave the plan and focus went to Resume |

### Part 4: what the first half left

| Check | Result |
|---|---|
| Font after an app restart and in a new tab | pass: Cascadia Mono, picked by its radio, was drawn in the Sidebar Shell and in a new tab after the restart |
| Ctrl+Shift+V in the Sidebar Shell | pass: no paste event, no clipboard read, no input sent. Ctrl+V gave a paste event. Both were caught before any text could arrive |
| A file held open without sharing stays listed in the + menu | pass: listed in the + menu and the empty panel while locked |
| Pasted commands on a stopped tab | not run: no step in the checklist sets one up |

### Part 5: the garbled lines

No font change is needed: changing the grid's width is enough.

1. Have the Sidebar Shell at 43 columns (sidebar 336 px), with its prompt, a long path, wrapped onto three rows and the cursor after it. Focus "Resize the sidebar" and press ArrowLeft eight times (34 columns). Each row of that prompt loses its tail: "PS C:\Users\Home Office\AppData\Lo" / "claude\s\...\scratchpad\l" / "ome\Marshell>".
2. Widen again. The lost characters do not come back.
3. Press Enter and narrow again. The older prompt now shows runs of blanks where the characters were ("         claude\s\...\scr" / "atchpad\l         ome\Marshell>"), and the new prompt is cut in its turn.

- **Where the damage is:** in the text xterm.js holds (read from its buffer), not only in what is drawn. The recorder saw no output arrive after the resize.
- **Likely cause, read from the code and not tested:** `node_modules/@xterm/xterm/src/common/buffer/Buffer.ts`, `_reflowSmaller` (line 372): with `reflowCursorLine` off, a wrapped line holding the cursor is skipped, "the program will handle fixing up", and its rows are then cut to the new width. Nothing under `src/` sets the option.
- **What stayed right:** the long output lines of a command (`S1` to `S4`, `M1` to `M5`) were re-wrapped correctly. A change of height alone (viewport 780 to 500 and back) garbled nothing. One page reload garbled nothing this time.
- **Also seen, cause not isolated:** once, an older prompt line in the main tab was found cut at 80 characters with the rest gone, after the Files pane beside it had been hidden and the sidebar widened. It may be the same thing. A new tab made through the API at 100 columns and then shown at its real width drew the typed command over its first prompt. A tab made through the New terminal dialog was not tried.

## Findings of the second half

4. **A click's refusal on a PowerShell or Git Bash live tab clears in silence** (9; live tab, record only). "The shell isn't at its prompt." is said, the reason goes at the next prompt, and "Press Resume to run what the bar shows." is not said.
5. **Three `ping` lines typed ahead into PowerShell leave the live bar enabled on return** (5; live tab, record only), where the checklist expects the refusal.
6. **Narrowing the Sidebar Shell loses the ends of the rows of the wrapped prompt line holding the cursor** (part 5). Not fixed. Not compared with `main` or with Windows Terminal.

## How the second half differed

- The clipboard holder could not save one of the formats then on the clipboard and stopped before changing anything, so nothing was pasted: check 5 went as terminal input.
- Keys to tabs off screen went through a terminal socket of the check's own. Plan requests and the bar, live region and toast changes were recorded by a script in the page.
- The app was stopped and started once, for the font and the "Ended last time" tabs.

## Outside the scratch, second half

`~/.claude/settings.json`'s modified time is unchanged, `~/.claude/projects/` holds nothing from this scratch, and `agy --version` stayed 1.6.4. The PowerShell history file was written during the run, but holds none of the check's commands. Both app trees were stopped (57 and 37 recorded processes), the check's own Claude Code sessions among them.
