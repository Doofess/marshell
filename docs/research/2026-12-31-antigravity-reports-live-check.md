# What Antigravity reports in a StackADE tab: live check for #799

- Date: 2026-12-31, about 10:06 to 10:29 local time (UTC+2).
- Versions: the first Antigravity tab ran `agy` 1.6.6 for cases 1 to 5 and the first try of case 6. `agy.exe` replaced itself at 10:13:57, so every later launch (case 6 again, case 8, the sign-in try) ran **1.6.7**. `agy --version` now prints `1.6.7`.
- Build: `needs-you-762-785` at `21bcd107` under `pnpm tauri dev` on Windows 11 Pro (10.0.26300), from the live checker's worktree. The earlier checker's app had ended and its worktree was gone, so its scratch folder was restarted on this checkout.
- Home: scratch `lc-791-1`, started with `-AgyAuth`, `AGY_CLI_OSC7501=on`, `AGY_CLI_OSC7501_MESSAGES=brief`. CDP on port 9333. StackADE's Antigravity setup (hooks and status line) was already in the scratch home, pointing into the scratch `mh\bin`.
- Recording: the OSC sequences were read from the pty frames the page received (CDP `Network.webSocketFrameReceived`). A `recorder` group beside StackADE's entries in the scratch `hooks.json`, and a wrapper in place of the status line that called StackADE's, wrote every body. The row text, the window title and the live region were read every 300 ms.
- Driving: CDP text and keys into the terminals. The mode was the default one (two Shift+Tabs from the Auto mode each tab opened in, although StackADE's dialog said "Manual"). Model: "Gemini Helium (High)", the default; no cheaper one was chosen.

## Form of the reports

- `ESC ] 7501 ; <keys> BEL`, keys joined with `:`. Example: `state=blocked:kind=permission:app=antigravity:msg=...`.
- `app` is exactly `antigravity`.
- `state`: `working`, `idle`, `done`, `blocked`. `kind` (only with `blocked`): `permission` or `question`. No `id` and no `title` in 66 reports. `msg` (base64) came on `blocked` and `done`, also with `AGY_CLI_OSC7501_MESSAGES=brief`.
- No OSC 9;4, OSC 9 or OSC 777 was seen (`AGY_CLI_OSC94` was not set).

## Results

"Flag" is the status line's `tool_confirmation_pending: true`. "Row" is StackADE's row today. Today every wait it sees reads "Waiting for You in the Terminal", "Needs you: question".

| Case | OSC 7501 | Hooks | Status line | End signal | Row and notice |
| --- | --- | --- | --- | --- | --- |
| 1. Colour screen | `blocked`, `kind=question` | none | `authenticating`, then `initializing` | none until the terms and trust are passed | "Idle". No wait shown |
| 1. Terms | nothing new (still the `blocked` above) | none | not seen to change | the next report (trust) | "Idle" |
| 1. Folder trust | `blocked`, `kind=permission` | none | not seen to change | `idle` at once on Yes | "Idle". No wait shown |
| 2. Permission, yes | `blocked`, `kind=permission` | `PreToolUse` (`run_command`) | `tool_use`, flag | `working` 35 ms after the key; `PostToolUse`, `Stop`, `done` | Needs you, then Working, Done. Banner |
| 2. Permission, no | `blocked`, `kind=permission` | `PreToolUse` only | `tool_use`, flag | `idle`; flag gone. **No `PostToolUse`, no `Stop`** | Needs you, then stays "Running Command", Working |
| 2. Permission, Esc | `blocked`, `kind=permission` | `PreToolUse` only | `tool_use`, flag | `idle` 70 ms after the key. **No `Stop`** | as for no |
| 3. `ask_question`, answered | `blocked`, `kind=question` | `PreToolUse` (`ask_question`, `args.questions[]`) | `tool_use`, **no flag** | `working`; `PostToolUse` (same `stepIdx`), `Stop`, `done` | **"Working": the wait is not shown** |
| 3. `ask_question`, Esc | `blocked`, `kind=question` | the same | the same | the same: Esc is "skip", the turn goes on to `done` | "Working", then Done |
| 4. Plan review (`/plan` mid-session, approved) | `blocked`, **`kind=permission`**, right after `Stop` | `write_file` with `ArtifactMetadata.RequestFeedback: true`; `Stop` `NO_TOOL_CALL`, `fullyIdle: true` | `reviewing`, `artifact_count: 1`, no flag | `working` when the last artifact is decided in `/artifact` (no Esc needed) | **"Done": the wait is not shown** |
| 4. Plan review (`/plan` first in a new conversation, rejected) | the same | the same | the same | `working`, `Stop`, `done` | "Done" |
| 5. Esc right after sending | `working`, then `idle` 70 ms after Esc | `PreInvocation` only. **No `Stop`** | not seen to change | `idle` | stays "Thinking", Working |
| 5. Esc mid-reply | `idle` 70 ms after Esc | `PreInvocation` only. **No `Stop`** | `working` to `idle` | `idle` | stays "Thinking", Working |
| 5. Esc during a command | `idle` 65 ms after Esc | `PreToolUse` only. **No `Stop`, no `PostToolUse`** | `working` to `idle` | `idle` | stays "Running Command", Working |
| 6. Subagent's permission | `blocked`, `kind=permission` | the subagent's `PreToolUse` (own `conversationId`, `rootConversationId` of the parent); the parent's `Stop` with `fullyIdle: false` | `subagents[].status: "waiting"`, flag, `agent_state` `working` then `idle` | `working` on `ctrl+k`; flag gone | "Done" for 0.3 s, then Needs you. Banner |
| 7. Normal turn | `working`, then `done` | `PreInvocation`, `PostInvocation`, `Stop` `NO_TOOL_CALL` | `working`, `idle` | `done` | Working, Done. Banner "Antigravity is done" |
| 7. Typing at the prompt afterwards | `idle` at the first characters | none | not seen to change | | the row does not change |
| `/clear` from a plan review | `idle` | none | `idle` | | the review wait ends |
| `/quit` | `idle` | none | | | the row returns to "PowerShell" |
| Sign-in missing | not tried: see below | | | | |

`terminationReason` was `NO_TOOL_CALL` in all 15 `Stop` bodies. `USER_CANCELED` was not seen.

## 8. The query

In a PowerShell tab with `AGY_CLI_OSC7501` and `AGY_CLI_OSC7501_MESSAGES` removed, `agy` 1.6.7 wrote `ESC ] 7501 ; ? BEL` to the terminal **once**, at start.

Order in the same burst: `CSI ?2026$p`, `CSI ?2027$p`, **`OSC 7501 ; ?`**, `OSC 11 ; ?`, then `CSI ?u`. No `CSI c` (device attributes) from `agy` was seen after it.

Nothing answered it. No report followed, at start or in a turn; hooks and status line went on as usual. A turn did not repeat the query. Whether a reply turns the reports on was not tried.

## Sign-in missing

A second home, `lc-791-1\home2`, was given to one shell tab as `USERPROFILE` and `HOME`. `agy` showed the colour, terms and trust screens again, with the same three reports, and then **was signed in**, with no sign-in screen. No sign-in file was in that home, so the sign-in comes from somewhere the home variables don't move (not looked for, no credential touched). A missing sign-in could not be shown.

## Terms

The data-use box was left unchecked, then "Done", as the owner allowed for this test profile.

## The clipboard from `mouseup` (for #792)

A temporary `mouseup` listener on `document` called `navigator.clipboard.writeText('lc791')`; the left button was pressed, moved and released over a terminal by CDP.

| Held | Result |
| --- | --- |
| about 1 s | Resolved. `navigator.userActivation.isActive` true |
| about 8 s (three tries) | **The promise neither resolves nor rejects** (still pending after 30 s) and the clipboard does not change. `isActive` false, `document.hasFocus()` true, the `clipboard-write` permission query says `granted` |
| Ctrl+C `keydown` right after an 8 s hold | Resolved |

No "not focused" error came, so focus emulation was not used. No permission prompt showed in a background capture of the window; that capture may not include one. The owner's clipboard text was put back.

## Ctrl+C on a highlight (part 1, from the earlier checker's report)

With a dragged highlight, Ctrl+C copied nothing in PowerShell, Command Prompt, `node` and a mouse-reading program with Shift+drag: the highlight went and `^C` was sent. PSReadLine's own Shift+arrow highlight was copied by PSReadLine. Git Bash and the harnesses were not tried. Not repeated here.

## Findings

1. **`kind` does not tell the waits apart.** A plan review and a folder to trust are `permission`; the colour screen is `question`. Only the hooks (`ask_question`, `RequestFeedback`) and the status line (`reviewing`) name them. Not fixed (#799).
2. **A plan review starts after `Stop`,** so today's row reads "Done" while `agy` waits. In one run, the approved plan's walkthrough (`RequestFeedback: false`) was also followed by `blocked`, `kind=permission` and `reviewing`. Not fixed (#799).
3. **A no and an Esc send no hook at all.** The report's `idle` and the status line are the only signals. Not fixed (#799).
4. **A row left "Running Command" by an Esc did not recover.** After Esc during a command, then `/clear`, a whole subagent turn ran to `done` and its `Stop`, and the row never changed; its subagent wait also showed no Needs you. In a fresh tab the same wait did. The cause was not looked into; seen once. Not fixed.
5. **Typing sends `idle`** after `done`. The spec's rule (no change on a Done row) covers it.
6. **Banners** of a dev build go out under PowerShell's app id. Windows' history held "Antigravity needs you" / "Waiting for You in the Terminal" and "Antigravity is done" entries; they carry no time, so they were not counted per wait.
7. Console: one Chromium issue ("A form field element should have an id or name attribute"), no error or warning at the end of the run.

## Stop

`live-check.ps1 stop` with `-AlsoStop` for the two `agy.exe` of this check's tabs stopped all 31 processes by PID and deleted the two copied sign-in files. `~/.claude/settings.json` kept its modified time (2026-12-28 20:22:19). The newest files in the real `~/.gemini` are older than the check. The owner's installed StackADE was not touched.

Raw recordings stay in `lc-791-1\agy-raw`; scrubbed hook bodies and report sequences for fixtures are in `lc-791-1\agy-scrubbed`.
