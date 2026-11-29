# Screen-reader pass (about 10 minutes)

Run this once per sub-review sign-off, with **Narrator** (Windows, built in) and again with **NVDA** (free, nvaccess.org). Real speech catches what no markup test can: things read twice, things never read, names that do not match what is on screen.

Open the review page (`pnpm review:build <out.html> 2c`, then the published link or a local server) in Edge or Chrome. Turn on the screen reader. Browse by Tab and arrow keys; use Insert+Space (NVDA) or Caps Lock+Space (Narrator) to leave browse mode where a step says "enter focus mode".

Tick a box only when you heard the phrase (small wording differences between Narrator and NVDA are fine; a missing or doubled phrase is a fail). Write what you heard next to any fail.

| Key | Narrator | NVDA |
| --- | --- | --- |
| Start / stop | Win+Ctrl+Enter | Ctrl+Alt+N |
| Stop reading | Ctrl | Ctrl |
| Read current item | Caps Lock+Enter | NVDA+Up |

## A. Window (sub-review B)

Go to the **Main window** section, the first dark window.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| A1 | Tab into the sidebar list | "Terminals, list" then a terminal by its name: "api-server, my-app …" (the name first, then project, what it is doing, the agent and its state, and no number) | ☐ | ☐ |
| A2 | Arrow Down through rows | Each row once, its name first and no number; the selected row says "selected" | ☐ | ☐ |
| A3 | Reach the lane while two requests wait | The "Needs you" region (it has no heading since slice 6aa-1); the targeted card reads who is asking, what for and how long it has waited | ☐ | ☐ |
| A4 | Move focus to another terminal (click a different row, or hold the navigation chord, arrow to a row and release) | Exactly once: "project · name" (and, if it is waiting, what it needs: "payments · billing is waiting for your approval") | ☐ | ☐ |
| A6 | Press the "Read the focused terminal's status" shortcut (Ctrl+Shift+G, ⌘G on a Mac) | "my-app · api-server: Working. Running npm test", every time you press it, even twice in a row | ☐ | ☐ |
| A7 | Clear the selection (navigation chord + Backspace) | "No terminal selected" | ☐ | ☐ |
| A9 | Tab to the shell panel's hide button | "Shell panel, button, expanded" then "collapsed" after Space; the name does not change | ☐ | ☐ |
| A10 | Tab through the status bar | The first thing is the terminal's project and name, then its facts; nothing is announced on its own | ☐ | ☐ |
| A11 | Read the empty window ("No sessions" story) | "No sessions yet. Start one with Ctrl+Shift+T." once, as plain text | ☐ | ☐ |

Pass rule for A: nothing is announced when the page loads, **no phrase is spoken twice for one change**, and "working", "thinking" or tool progress is never spoken.

## B. Launcher and palette (sub-review C)

Go to the **Launcher** section.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| B1 | Tab to the first chip | "Program: Claude, combobox, collapsed" | ☐ | ☐ |
| B2 | Open it (Space), arrow down | The groups "Agents", "Shells", "Tools", then each program by name | ☐ | ☐ |
| B3 | Pick a shell (PowerShell) | The sentence changes; there are no mode, pace or worktree chips to Tab to | ☐ | ☐ |
| B4 | Tab to the prompt field | "Run a command first (optional)" (agents: "What should Claude do first? (optional)") | ☐ | ☐ |
| B5 | Type a folder that does not exist | "No folder matches …" once | ☐ | ☐ |
| B6 | Press Esc in the folder field | Focus returns to the folder chip, and Esc again closes the sheet | ☐ | ☐ |

Go to the **Command palette** section.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| B7 | Focus the search field, and type `scr` | The option for the scratch terminal is read first: "Go to <project> · scratch …" with its state | ☐ | ☐ |
| B8 | Type `6` | No terminal is picked by number. Only commands and terminals whose text holds 6 are listed | ☐ | ☐ |
| B9 | Type `#4` | Read as text: only commands and terminals whose text holds "#4" are listed, and no terminal is picked by a number | ☐ | ☐ |
| B10 | Arrow through the results | One option at a time, each with its group; the active one says "selected" | ☐ | ☐ |

## C. Approve card (sub-review A, if you touched it)

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| C1 | Tab to a card | Who is asking, what for, the exact payload; risky cards say why before the buttons | ☐ | ☐ |
| C2 | Press the buttons inside the first half-second | Nothing happens (the buttons are inert for the first 500 ms), then they work | ☐ | ☐ |
| C3 | Decide | The receipt is read once ("Allowed · npm test") | ☐ | ☐ |

## D. Batch 3 A: onboarding

Go to the **Onboarding** section.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| D1 | Tab through the Detected list | Each row as "Claude Code, version 2.1.296" with the whole config path; a missing one says "Not installed" | ☐ | ☐ |
| D2 | Tab to a consent switch | "Approve from anywhere, switch, on" (or "off"); an unavailable switch is read as unavailable, with its reason as the description | ☐ | ☐ |
| D3 | Tab to View exact changes and press Enter | The button is read as expanded; the diff is a figure labelled "Exact changes to <path>", and added and removed lines say "added" and "removed" | ☐ | ☐ |
| D4 | Tab through the sounds | "Play Needs you sound", "Play Escalation sound", and so on, without reading the triangle | ☐ | ☐ |
| D5 | Tab into the first-session launcher | The sheet is read as the launcher, and Enter starts a session | ☐ | ☐ |
| D6 | Move between the four steps | The current step is read as "current step"; nothing is announced on its own | ☐ | ☐ |

## E. Batch 3 B: doctor and settings

Go to the **Doctor** section, then **Settings**.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| E1 | Tab through the Doctor rows | Each row as "Warning, Approve from anywhere is not installed" (severity word first), then what it means and the file | ☐ | ☐ |
| E2 | Open the fix sheet (Fix 4 issues) | The dialog's title is read on open ("Fix 4 issues"), and focus is on the title, not on a button | ☐ | ☐ |
| E3 | Tab through the fix sheet | The diff is a figure labelled "Changes to <path>"; Cancel, then Fix 4 issues; nothing is applied by Enter on the title | ☐ | ☐ |
| E4 | Apply the fix (the story's Fixed state) | The receipt is said once: "Fixed 4 issues. 2 sessions pick this up after a restart." and nothing is read twice | ☐ | ☐ |
| E5 | Tab to a scope badge in Settings | "Managed" with its description "Set by your organisation. Marshell can't change it." | ☐ | ☐ |
| E6 | Tab to a locked value | It is read as unavailable, followed by the reason | ☐ | ☐ |
| E7 | Move through "Edit as" | "Edit as, radio group, Form, selected"; arrows move between Form and Raw | ☐ | ☐ |
| E8 | In Raw mode with a mistake, Tab into the text area | The line and column of the mistake are read as the description ("Line 3, column 23: ...") | ☐ | ☐ |

## F. Batch 3 C: Departures, banners and the tray

Go to the **Departures** section, then **Notifications**, then **Tray and icon**.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| F1 | Tab into the board and arrow down to a gate row | "api-server, needs you, ..." the whole row read from its cells, and "Gate calls" as the group | ☐ | ☐ |
| F2 | Press Y on a row that needs you | The request opens inline under the row and is read as an approve card; Enter on the row jumps to the session and never answers it | ☐ | ☐ |
| F3 | Press Replay animations | Nothing is announced: the flipping cells are not a live region; the new status is read only when you move to the row | ☐ | ☐ |
| F4 | Read a banner (Notifications section) | The title, then the body ("api-server needs you. Wants to run npm test"), then the buttons Allow and Deny (Linux: Open); a risky one reads Review only | ☐ | ☐ |
| F5 | Move through the tray menu | "Open Marshell, menu item", then each waiting terminal as "project · name: phrase", "Go to the oldest waiting terminal, Ctrl+Shift+N", and the disabled line as unavailable | ☐ | ☐ |
| F6 | Move to the tray icon | "Marshell, 2 need you" as one image, with no drawing details read | ☐ | ☐ |

## G. The live tray and the close dialog (phase 4b, at release sign-off)

Run this one in the installed app, not the review page. Have two sessions waiting, and no close choice saved yet. To reset the choice, delete `close_to_tray` from `settings.json` in a scratch `MARSHELL_HOME`.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| G1 | Press Win+B, arrow to the Marshell icon | "Marshell · 2 need you", read once | ☐ | ☐ |
| G2 | Press Shift+F10 or the Menu key, then move through the menu | "Open Marshell", then each waiting terminal as "project · name: phrase", then "Go to the oldest waiting terminal" with Ctrl+Shift+N, then "Pause notifications", "Notifications…" and "Quit Marshell" | ☐ | ☐ |
| G3 | Close the window with Alt+F4 | A dialog: "Marshell keeps running in the tray, so your sessions keep going.", with focus on "Keep running in the tray" | ☐ | ☐ |
| G4 | Press Escape | The dialog closes, focus is back where it was, and the window stays open | ☐ | ☐ |
| G5 | Alt+Tab to the window | Its title starts with the count: "(2) …, Marshell" | ☐ | ☐ |

## H. The live Departures board (phase 4c, at release sign-off)

Run this one in the installed app, not the review page. Have three sessions open, one of them waiting, and focus in a terminal.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| H1 | Open the palette (Ctrl+K), choose "Open Departures board"; then close it and open it again from the tray's "Open Departures" | "Departures, dialog", then the active row read whole from its cells, name first, as in F1 | ☐ | ☐ |
| H2 | Keep the pointer over the board while a second session starts needing you, then arrow to its row | Its row reads "Moves up when you move away"; its status cell reads its final text once, with no letters read while it flips | ☐ | ☐ |
| H3 | Press Tab, then Shift+Tab, repeatedly | Focus stays inside the board | ☐ | ☐ |
| H4 | Press Escape | The board closes and focus is back in the terminal it came from | ☐ | ☐ |

## I. Terminal attention and stuck (phase 4d, at release sign-off)

Run this one in the installed app, not the review page, with a scratch `MARSHELL_HOME`. Have a plain PowerShell session without hook status and a hooked agent session open. Keep another session selected while the shell prints its notification; opening the notifying session clears its attention.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| I1 | In the plain shell, run `Start-Sleep 5; Write-Host "$([char]27)]9;Build done$([char]7)"`, switch to another terminal before it prints, then read the shell's sidebar row without opening it | Its name and project, "Build done", and "Needs you: question" | ☐ | ☐ |
| I2 | Have the hooked agent repeat the same tool call with identical input nine times within four minutes, then read its sidebar row | "Same command 9× in 4 min" with the row's name; the dashed ring's reason is readable as text, with no needs-you announcement or count increase | ☐ | ☐ |
| I3 | Open Notifications and Tab to the switch in "Terminal programs" | "Alerts from terminal programs (bell, OSC 9, OSC 777), switch, on" by default, with "Off: the row still changes, with no banner or sound." as its description | ☐ | ☐ |
| I4 | Press Space on that switch, then press Space again | The same switch is announced "off", then "on" | ☐ | ☐ |

## J. The text editor (slice 6q-4a, at release sign-off)

Run this one in the installed app, not the review page, with a scratch `MARSHELL_HOME`. Have a small text file `notes.txt` and a Markdown file to open, and a second program, such as Notepad, to change `notes.txt` on disk.

| # | Do | You should hear | Narrator | NVDA |
| --- | --- | --- | :-: | :-: |
| J1 | Open `notes.txt` in the side pane and move focus into the editor | "notes.txt, editor", that it is a multi-line edit field, and its hint "Esc, then Tab, leaves the editor" | ☐ | ☐ |
| J2 | Type a word | The characters as typed and nothing else, with no announcement per key; the tab's name now ends ", unsaved" | ☐ | ☐ |
| J3 | Press Ctrl+F, then Esc | "Find"; Esc closes the find bar and focus stays in the editor | ☐ | ☐ |
| J4 | Press Ctrl+G | "Go to line" | ☐ | ☐ |
| J5 | Press Esc, then Tab | Focus leaves the editor to the next control | ☐ | ☐ |
| J6 | Press Ctrl+S, then Tab to the "Undo" button (it is reachable after the editor) and press it | "Saved notes.txt."; then "notes.txt is back as it was before the save." | ☐ | ☐ |
| J7 | With no unsaved edits, change one line of `notes.txt` in the other program and save it there | "notes.txt changed on disk. 1 line changed." | ☐ | ☐ |
| J8 | Type in the editor, then change `notes.txt` in the other program | "notes.txt changed on disk."; the group with "Keep mine" and "Take disk" is reachable with Tab; the bar did not move focus | ☐ | ☐ |
| J9 | Close the tab with unsaved edits | A dialog: "Save the changes to notes.txt?", "Its unsaved edits are lost if you don't save them.", with focus on "Save"; Escape closes it and focus is back where it was | ☐ | ☐ |
| J10 | Set the read-only attribute on `notes.txt` and open it, then move focus into the editor | "notes.txt, read-only", and the line "notes.txt is read-only on disk." | ☐ | ☐ |

## Recording the result

In the review page's sign-off, answer with the table's letters (A to F): for example **"Screen reader: A pass, B fail (B6: focus went to the page, not the chip), C pass, Narrator and NVDA"**. A fail is a bug to fix before the sub-review is signed off, not a note for later. Put anything surprising (a phrase that is correct but long or odd) in `docs/IDEAS.md`.
