# Closing with shells open live check (#764)

- Date: 2026-12-30, 12:10 to 12:23 local time (UTC+2; the app's log is in UTC).
- Build: `fix-close-popup-764` at `89a303b2` under `pnpm tauri dev` on Windows 11 Pro (26300). One comparison run on `main` at `870cfba0`, same worktree and scratch.
- Home: a scratch `STACKADE_HOME`, `CLAUDE_CONFIG_DIR` and `STACKADE_CLAUDE_SETTINGS` in `C:\dev\livecheck-scratch\close-764`, with CDP on port 9333. `onboarded: true` and `close_to_tray: false` set through `PUT /v1/settings`, then a reload.
- Data: the Sidebar Shell, three PowerShell tabs (folders `alpha`, `beta`, `gamma`) and one Claude Code tab in Plan mode (`proj`, added so that a mode could be compared after the restart), made through `sessions.create`. Before each closing every ended tab was resumed, and a command typed into each PowerShell tab and the Sidebar Shell wrote a file, so all were known to run.
- How it was driven: a Node script on CDP clicked the title bar's Close button (`Input.dispatchMouseEvent`) and recorded console messages, `/v1/` requests, a `MutationObserver` on the Sidebar Shell and screencast frames until the page went. No desktop input.

## Results

| Check | Result |
| --- | --- |
| Closing with shells open starts no new shell | Pass, 5 of 5. No `session started` after the first `session ended` of a closing. |
| Windows shows no "Application Error (0xc0000142)" | Pass, 5 of 5. No System log event (`Application Popup`, 26) from 12:10 to the end of the check. |
| Nothing the app started is left | Pass, 5 of 5. All 31 processes of each tree were gone 8 s after the page went. |
| What the core logged about a refusal | Nothing: `logs/stackade.log` has no line for a refused start. The refusal shows only in the window: `POST /v1/shell-panel` answered 503 "StackADE is closing, so it starts no new terminal." |
| Tabs come back as after a normal quit | Pass (after run 1 and after run 5). The same four tabs, "Ended Last Time", folders `alpha`, `beta`, `gamma`, `proj`; the Claude tab still in Plan mode; a fresh Sidebar Shell. The Close button with `close_to_tray: false` is the normal quit; the tray's Quit was not run. |
| Console | Pass: no CSP violation and no uncaught error. Runs 1, 2, 4 and 5 log one warning, "Could not start the shell panel ApiError: StackADE is closing, so it starts no new terminal." |

### The runs

| Run | Click (local) | Page gone after | Sidebar Shell ended | New shell asked | `session started` after | "The shell didn't start." shown |
| --- | --- | --- | --- | --- | --- | --- |
| 1 | 12:15:39 | 1.9 s | 1st of 5 | refused at +455 ms | none | from +468 ms, about 1.4 s |
| 2 | 12:17:09 | 1.3 s | 4th of 5 | refused at +1033 ms | none | from +1045 ms, about 0.2 s |
| 3 | 12:18:08 | 1.4 s | 5th of 5 | no request seen | none | not shown |
| 4 | 12:18:56 | 1.4 s | 3rd of 5 | refused at +883 ms | none | from +891 ms, about 0.55 s |
| 5 | 12:19:37 | 1.7 s | 2nd of 5 | refused at +713 ms | none | from +721 ms, about 0.9 s |
| `main` | 12:22:24 | 2.0 s | 4th | answered 200 at +1662 ms | **one**, 67 ms after the Sidebar Shell's end | not shown |

On `main` the log reads:

```
10:22:25.828961Z  session ended    tab_id=tdc0d5c10435f exit_code=1
10:22:25.895538Z  session started  tab_id="tc70db60f50b3" agent=shell program="pwsh.exe"
```

The window showed the new shell's terminal from +1710 ms. That run logged no end for the Claude tab, and Windows raised no error box that time.

## What the window shows between the click and its end

It stays for 1.3 to 1.9 s. The tabs turn to "Exited with Code 1" one by one, the selected terminal prints "Process exited with code 1. Terminal ended. Close it with Ctrl+Shift+W." with an "Exited with code 1." bar and its Resume button, and the Sidebar Shell shows "The shell didn't start." with "Try again" (with the owner already, on #764).

## Not covered

- A start already under way when closing begins (the core ends it and logs "ended a terminal as it started: closing"): the timing never fell that way.
- A Windows shutdown or sign-out (#768).
