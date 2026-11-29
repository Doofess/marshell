# Terminal ids live check (slice 6aa-1)

- Date: 2026-11-28, 13:30 to 13:50 local time.
- Build: `phase-6aa-1` under `pnpm tauri dev` on Windows 11 Pro (26300). It started at `ccb02697` after the rebase onto #227. The lane's header change (`0257e134`) and the two fixes below arrived through Vite's hot reload during the check.
- Home: a scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `USERPROFILE` and `MARSHELL_CLAUDE_SETTINGS`, with CDP on port 9333. Onboarding was left as the app opened it. The app started its own first-run Claude Code tab in the scratch default folder, and that tab stayed at Claude's theme picker.
- Data: a scratch git repository `home\billing` (one commit) with a `src\api` folder. The terminals were created through `sessions.create` over CDP:
  - three `pwsh -NoLogo` terminals, two at the project folder and one in `src\api`;
  - two default-shell terminals ("PowerShell 7") at the project folder;
  - two Claude Code terminals, one at the project folder and one in `src\api`;
  - one `cli-check` run of a script that wrote the CLI's answers to the scratch folder.
- How it was driven:
  - CDP evaluations and keys in the webview: two Enters, on a `cd src\api` and an `echo` of the id variables typed into terminals the check started, plus Ctrl+Shift+K, Ctrl+Shift+O and Ctrl+Shift+1.
  - Permission requests held through the local API with the 2.1.302 `PermissionRequest` fixture, then denied on the card.
  - Emulated forced colors (not a real high-contrast theme).
  - Three screenshots.
  - No desktop input.
- Afterwards the real `~/.claude/settings.json` kept its date (2026-11-26 20:29:21).

## Results

| Check | Result |
| --- | --- |
| A terminal's id is its tab id, in its environment | Pass. The `cli-check` terminal printed `TERMINAL_ID=[t055b76abcb75] TAB_ID=[t055b76abcb75] SESSION_NUMBER=[]`. The shell panel's shell, after "Move PowerShell to the list", printed `id=t24b22293cd47 tab=t24b22293cd47 num=[]`. |
| `marshell list` and `list --json` | Pass. The table's columns are `ID PROJECT NAME AGENT STATE MODE CWD`, and each row shows the tab id and `billing` as the project. The JSON has `id` and `tab_id` with the same value, and no `number`. |
| The number forms give the pointer | Pass. `send 5 hi`, `send '#5' hi` and `focus 3 --start` each printed "Terminal numbers are gone. Use the ID from `marshell list`." with exit 1. `focus 3 --start` started nothing and brought nothing to the front. |
| The id is taken in any case | Pass. `send T36001071DEF6 'hello from the check'` printed "Filled terminal t36001071def6's prompt line." (exit 0). `send tffffffffffff hi` printed "No terminal tffffffffffff." (exit 1). |
| `--session` gives the usage error | Pass. `open --session x a.md` printed "--session is now --terminal." and the usage (exit 2). `open --terminal t3e6e52b5b97e README.md` exited 0. |
| No number in the app | Pass. No `.session-number` or `[data-number]` element. Three same-named rows draw "Shell billing" and are named "Shell, 1 of 3, billing. Terminal program, Idle." up to "3 of 3". |
| The repeated name's folder follows the shell | Pass. A `cd src\api` in the second "PowerShell 7" moved its `subfolder` from "" to `src\api`. A `pwsh -NoLogo` started with its own argv prints no folder report around its prompt, so its folder stays where it started, as decision 6 says. |
| The tray adds the folder to a repeated name | Pass. With a request held on each Claude Code twin, the tray state in the app gave the items "billing · Claude Code: Wants to run `python -c "print(4242)"`" and "billing · Claude Code (src\api): Wants to run …". These came from `trayItems` on the state the app held, because the native menu wasn't opened. |
| A notification adds the folder | Not seen live. The window was in front and focused, so no banner was raised, and the check doesn't move focus. The notification database had no toast from the dev build. The engine's own tests cover the meta line. |
| "2 of 3" is heard, never drawn | Pass. The card was named "billing · Claude Code, 1 of 2: Run a command". The palette's options were named "Go to billing · PowerShell 7, 2 of 2, billing, Idle" while drawing "PowerShell 7 billing", and the header group was "billing · PowerShell 7, 2 of 2". |
| Palette and shortcut sheet | Pass. The palette's placeholder is "Type a command or a terminal's name", with the groups "Open terminals", "Terminals", "In the terminal", "Window" and "App". The shortcut sheet's headings are "Navigation", "Terminals", "In the terminal", "Window" and "App". |
| Ctrl+Shift+1 does nothing | Pass. The selection stayed on the same row. |
| A restart keeps the ids, from an older build's layout | Pass. Before the restart `layout.json` got scrambled numbers (40 down to 31) and an extra `next_terminal`. All ten tabs came back with the same ids in the same order, as "Ended last time" rows, and the twins still read "1 of 3". |
| The needs-you bar's header is gone (decision 12, asked during this check) | Pass after finding 1. With nothing waiting nothing sits above the list. While two requests were held, the card and the one-liner sat at the top with no header and no "+N more". |
| Forced colors (emulated) | Pass. The list starts at the top, the selected row has its outline, and the footer is at the bottom. |

## Findings

1. **Without the lane, the sidebar's footer was drawn over the shell panel.** The header change (`0257e134`) makes the lane render nothing when nothing waits. The sidebar is a grid whose children were placed in order, so every part moved up a row: the footer's Menu button and Doctor glyph landed on the shell panel's header, with an empty 40 px band below. Fixed in `8e7d01cf`, which gives each part a named grid row. Its failing-first test is "places each part in its own named row, so a lane that draws nothing moves nothing up" (`Sidebar.css.test.ts`). Measured live afterwards: list 40–486, shell panel 486–740, footer 740–780.
2. **The lane's one-liner named its terminal by its bare name.** It read "Claude Code Run a command <1m. Needs permission.", while the card read "billing · Claude Code, 1 of 2". Fixed in `9c4c3def`: the one-liner draws "billing · Claude Code" and is named with the place. `LaneRow.test.tsx` failed first, with a name that began "pwsh".
3. **The shell panel's shell is named "PowerShell 7" once it is in the list, but "PowerShell" in its "Move PowerShell to the list" button.** That comes from shell detection on main, not from this slice. Not fixed.
