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
