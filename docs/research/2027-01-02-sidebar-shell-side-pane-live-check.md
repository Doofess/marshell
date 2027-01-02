# Sidebar Shell and side pane live check (#843, part of #491)

- Date: 2027-01-02, 20:46 to 20:56 local time.
- Build: `fix-shell-focus-843` at c29b62f2 under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch `STACKADE_HOME`, `CLAUDE_CONFIG_DIR` and `STACKADE_CLAUDE_SETTINGS`, with CDP on port 9333. Both hook consents were skipped in onboarding. No harness was started.
- Data: tab A in `work\alpha` (`git init`, two untracked files), tab B in `work\beta` (no git, one file), `shell-own.txt` in the scratch default folder, and a page at `http://127.0.0.1:8843/` from a small node server that logs each request. Tabs were made with `sessions.create` over CDP.
- How it was driven: CDP clicks and keys, `evaluate_script` reads of the side pane, synthetic `mousemove` for the link hover, screenshots. No desktop input.

## Results

| Check | Result |
| --- | --- |
| 1. Focus in the Sidebar Shell changes nothing in the side pane | Pass. Before and after a click into the shell, typing there and Ctrl+Shift+S (from the editor and again from the shell): panels Browser, Files, Changes; active tabs `lc843 /alpha` and `alpha-notes.txt`; width 321; split 246/246; address `http://127.0.0.1:8843/alpha`. The server logged one request for `/alpha` for the whole check, also after hiding and showing Browser, so the page was not reloaded. |
| 2. Selecting a tab switches the side pane | Pass. B showed "No pages open", `beta-notes.txt` and "No git repository"; A came back with its page, file and changes. The same with the keyboard in the shell before the click. |
| 3. The side pane's shortcuts from the shell act on the selected tab | Partly fail. Ctrl+Tab, Ctrl+Shift+H, D, A and Q acted on A's pane. With no panel expanded, hiding left the keyboard in the shell. With a panel expanded, hiding did not: Finding 1. |
| 4. Esc in the side pane goes to the selected tab's terminal | Pass from the Changes tree and the address bar. In the editor Esc stays, as its status line says ("Esc, then Tab, leaves the editor"). In the narrow Files panel, Esc in the tree's filter closed the tree and went to the editor. See Finding 3. |
| 5. No path links in the Sidebar Shell | Pass for paths: on hover the same printed path showed the link pointer in A and none in the shell. The web address showed the pointer in both. Ctrl+click on the web link in the shell opening the system browser: left to the lead. |
| 6. `stade open` typed in the shell | Pass for the window: nothing opened and it said "The Sidebar Shell has no side pane. Move it to the list first." The command printed "That address can't be opened in the side pane." and exited 1 (Finding 2). |
| 7. Expanded panel of A, keyboard in the shell, a tab picked | B picked (nothing expanded there): the keyboard went to B's terminal, and `zz1` arrived there. A picked from B: it went into A's expanded editor, and `zz2` was typed into `alpha-notes.txt`, which auto save wrote. A's row clicked while already selected: the keyboard stayed on the row, and `zz3` went nowhere. No key reached the shell by mistake. |
| 8. No tab open, then a tab | The shell's panel and `shell-own.txt` came back after the tab closed. With a tab open again, "Move PowerShell 7 to the list" took the file along to the new tab. |
| 9. Unsaved edit in the shell's own pane | Kept. `UNSAVED-SHELL` stood, marked unsaved, after each of two open-and-close rounds. It went along to the moved tab, and auto save wrote it to disk once that tab's Files panel showed it. |
| Console | Pass: no CSP violation and no uncaught error from the app. One 422 was the check's own malformed `sessions.create` call, and one "form field element should have an id or name attribute" issue. |

## Findings

1. **Hiding an expanded panel from the Sidebar Shell moves the keyboard to the tab's terminal.** A's Files expanded, a click into the shell, then Ctrl+Shift+Q or Ctrl+Shift+D: focus ends on A's terminal. Repeated with Changes and Ctrl+Shift+H, then `zz4` typed: it appeared at A's prompt, not in the shell. In a harness tab the keys would reach the agent. With nothing expanded the keyboard stays in the shell. Not fixed.
2. **`stade open` from the shell prints a reason that doesn't fit.** For a file it says "That address can't be opened in the side pane." The branch sends the `address` refusal on purpose (`src/features/pane/opens.ts`: the core has no code for this yet). The window's message is right. #491's rest covers the core's refusals.
3. **Esc on a side-pane header button does nothing.** With focus on "Files menu", Esc left it there; typing then showed "No terminal selected · Tab to select a terminal". The branch's diff changes no Escape handler. Once, Esc after a click into the editor left focus on the window's main area; three further tries did not repeat it. Not fixed.

## Second check

- Date: 2027-01-02, 21:09 to 21:25 local time.
- Build: `fix-shell-focus-843` at 0c2d5adf, the same kind of scratch homes. Both hook consents were skipped. No harness was started.
- Data: tabs A (`work\alpha`, `git init`, two untracked files), B (`work\beta`) and C (`work\alpha`). C's shell was ended with `exit` (Exited). The app was then stopped and started again with `live-check.ps1 restart`, which left all three "Ended last time"; A and B were resumed, C stayed.
- How it was driven: CDP clicks and keys. Where the keyboard was is `document.activeElement`; where typed markers arrived was read from each terminal with `/v1/sessions/{id}/peek` and from the editor's text. No desktop input.

| Check | Result |
| --- | --- |
| 1. Expanded panel of A, a click into the shell, then the panel's key | Pass, three times. Files and Ctrl+Shift+Q (side pane), Files and Ctrl+Shift+D, Changes and Ctrl+Shift+H: before, the shell; after, the shell; the marker was in the shell alone. |
| 2. The same on a stopped tab, then Enter | Pass on an Exited tab (Files expanded, Ctrl+Shift+Q, marker and Enter): shell before and after, still `exited`. Pass on an Ended tab, which has no terminal: the keyboard stayed in the shell when the Resume bar was drawn again, the marker and Enter went to the shell, and the tab stayed `ended`. |
| 3. Keyboard in the shell, a tab picked by its row | B: to B's terminal, marker in B. A with Files expanded: into A's editor, marker in the editor. C Ended with no expanded panel: to C's Resume button. An Exited tab with no expanded panel puts it in its terminal, not on Resume. From one tab with an expanded panel to another it stays on the clicked row: Note 1. |
| 4. Esc from expanded Changes; History closed | Pass. Esc: from the Changes tree to A's terminal, marker in A. History opened and closed with Ctrl+Shift+Y, keyboard in History's search box: back to A's terminal, marker in A. |
| 5. Nothing expanded, side pane hidden and shown from the shell | Pass. Hiding left the keyboard in the shell, marker in the shell. Showing moved it into the pane (the Files editor), as a shown pane takes it. |
| Console | Pass: no CSP violation and no uncaught error. The 404s are the check's own `peek` calls on ended tabs; one "form field element should have an id or name attribute" issue. |

Finding 1 above is fixed.

### Notes

1. **Between two tabs with an expanded panel, a row click leaves the keyboard on the row.** Seen A to C and C to A, with the shell focused before the click. The typed marker arrived nowhere, so nothing reached the shell. The same pick from B, which had no expanded panel, went into the panel. It fits the plan's "A keyboard that is somewhere drawn stays there" (slice on the expanded panel), so it is not filed as a finding. Whether `main` does the same was not checked.

## Third check

- Date: 2027-01-02, 21:55 to 22:20 local time.
- Build: `fix-shell-focus-843` at 0dddf666, the same kind of scratch homes. Both hook consents were skipped. No harness was started.
- Data: tabs A (`work\alpha`, a page at `http://127.0.0.1:8843/alpha`), B (`work\beta`) and C (`work\gamma`, Files open on `gamma-notes.txt`). The app was stopped, `"elevated": true` was set on C in the scratch `layout.json`, and `live-check.ps1 restart` started it again, which left all three "Ended last time". Nothing elevated was started and no UAC prompt was raised: Resume from another tab only shows an administrator tab's bar.
- How it was driven: CDP clicks and keys. Where the keyboard was is `document.activeElement`; where markers arrived was read with `/v1/sessions/{id}/peek`. The narrow window (1000 px wide, Sidebar expanded, side pane covering) was set with `SetWindowPos` and `SWP_NOACTIVATE`. Under 960 px the sidebar folds to the rail and the Sidebar Shell is not drawn. The page's own CDP target answered on `[::1]:9333` (the app's is on `127.0.0.1:9333`) and was driven over a WebSocket from node.
- What Esc in the page could not prove: a CDP Escape sent to the page's target did not reach the app (the WebView2 accelerator handler did not see it), and a CDP click in the page did not move native focus to it. The event that handler sends the app, `browser://key` with `Escape` and the page's own key, was emitted from the app's webview instead, with the keyboard read in the shell. So the app's side of Esc ran; a real Esc key in a page (the accelerator handler and `focus_app`) is left to the lead.

| Check | Result |
| --- | --- |
| 1. Esc in a web page, narrow window, tab A | Pass for the app's side, real key left to the lead. Before: the Sidebar Shell's input. After: A's terminal, and the pane was hidden. `zzesc1` arrived in A and not in the shell. |
| 2. The same on an "Ended last time" tab | Pass for the app's side, real key left to the lead. Before: the shell. After: A's "Resume" button, pane hidden. `zzesc2` reached neither the shell nor any tab, and A stayed ended. |
| 3. Resume for a stopped administrator tab C from its row's menu ("Reopen as administrator"), A selected, keyboard in the shell before the menu | Pass. C was selected, the keyboard was on C's bar button, and its expanded Files was back beside the bar. `zzres3` was not in the shell, `gamma-notes.txt` kept its hash and the editor its text, and C stayed ended. |
| 4. Files expanded, Ctrl+Shift+D from the shell, on running A and on ended B | Pass. The keyboard stayed in the shell and the marker went there. On ended B, marker and Enter went to the shell and B stayed ended. |
| 4. Files expanded on A, B's row clicked from the shell | Pass. To B's terminal; `zzpick6` arrived in B alone. |
| Console | Pass: no CSP violation and no uncaught error. The 404s are the check's own `peek` calls on ended tabs; one "form field element should have an id or name attribute" issue. |
