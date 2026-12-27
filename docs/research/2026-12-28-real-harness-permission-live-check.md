# Right-click and permission questions with the real harnesses (#370, #715, #716, #719)

- Date: 2026-12-28, 00:56 to 01:15 local time (UTC+2).
- Build: `live-check-real-harnesses` at `21cd5601` (the tree of `main`) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Harnesses: Claude Code 2.1.358 (Manual mode), signed in by the owner inside the scratch home. Codex CLI 0.180.0 was signed in the same way but **not tested**. Antigravity not used (`agy --version` 1.6.4 before and after).
- Home: scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `MARSHELL_CLAUDE_SETTINGS` and a short scratch `CODEX_HOME`. No sign-in was copied. CDP on port 9333. Onboarding allowed Claude Code and Codex and skipped Antigravity.
- **Cut short:** free commit memory fell to 0.6 GB at 01:15, so the check was stopped. The largest processes then were two `rust-analyzer` (about 3.4 GB each), the check's own Vite server (2.6 GB), a `node` and a `tsc` that were not the check's.
- How it was driven: the `webview` MCP server (CDP keys only), local API calls made from the page, the dev build's Windows notification history, and a recorder of the sidebar row (100 ms).
- Added by the check, in the scratch home only: a hook on every Claude Code event that logs its input and denies a command that contains `lc-deny`.
- Window: the owner left the dev window in front, and Marshell raises no notification then. It was minimized with its own button and shown again with `SW_SHOWNOACTIVATE`; Windows gave the foreground to another window. The webview tool keeps `document.hasFocus()` true, so from 01:04 the check overrode it to `false`, matching the real window.

## Results

| Check | Result |
| --- | --- |
| #715: Claude Code asks in its own terminal at once, no card, `/v1/permissions` empty | Pass. Its dialog ("1. Yes", 2, "3. Yes, and switch to auto mode", "4. No", "esc to cancel") came with `PermissionRequest`. |
| #715: the row says so, with one notification | Pass. "Wants to Run Bash", "Needs you: permission", within 0.1 s; one "Claude Code needs you" per question. A second one after 60 s for a question left open (the planned reminder). |
| #719: Enter turns the row to plain "Working"; Done with one notification | Pass. "Working" at 01:04:32 for a 60 s command, "Done · ok" at 01:05:37, one "Claude Code is done". |
| #719: a number key | Pass. "1": "Working" at 01:06:07, Done at 01:07:11, one notification. |
| #719: Esc and a no | The row turns to "Working" at the key, then **stays there** (finding 2). |
| #719: two requests, one after the other | Pass. Enter on the first; "needs you" again for the second within a second, with its own notification. |
| A subagent's `PermissionRequest` carries `agent_id` | **Yes** (and `agent_type`), as do its `SubagentStart`, `PreToolUse`, `PostToolUse` and `SubagentStop`. |
| The main session's `Stop` while a request is open | With a background subagent: main `Stop` at 01:13:56.969, the subagent's `PermissionRequest` at 01:13:57.067. The dialog then stood over a main turn that had ended. A main `Stop` while the main session's **own** dialog was on screen was not seen. |
| #727, point 1 | **Reproduced** (finding 3). |
| Typing guard: `/send` while a question is open | Pass: 409 `{"reason":"waiting"}`. |
| Typing guard: `/input` while a question is open | **Fail** (finding 1). |
| Typing guard with a real multi-step question | **Not run.** |
| #370 and #716 in the real Claude Code and at Codex's prompt | **Not run.** |
| Codex: dialog keys, `y` and `p`, `Stop` while it asks, the whole Codex list | **Not run.** |
| #695: Esc before any reply or during one | **Not run.** Esc and no at a permission prompt give `Interrupt` (finding 2). |
| Console | **Not read** as a whole. The only errors reported by the check's own calls were its refused requests (one 422 for a bad body, 409s). |

## Findings

1. **`/v1/sessions/{tab}/input` types into an open question, and can approve it.** With a subagent's dialog open and the row at "Wants to Run Bash", `POST .../input` with the text `1` was accepted at 01:14:15; `PostToolUse` followed at 01:14:15.826 and the file was written. The same route took text while the main session's dialog was open. The review sheet's "Ask <agent> to fix them" goes this way (`askAgent` in `src/features/sessions/LiveApp.tsx`; `input` in `crates/core/src/server/sessions.rs` has no open-question check). This is finding 2 of 2026-12-27, still there. Not fixed.
2. **After Esc or a no, the row says "Working" for as long as nothing else happens.** Claude Code sends `Interrupt` at once (Esc at 01:07:40.636; "4. No" at 01:10:27.902), and no `Stop`, `PostToolUse` or `idle_prompt` after it: none came in the 150 s and 100 s watched. Marshell registers no `Interrupt` hook for Claude Code. The row kept "Working" until the next prompt (01:10:16 and 01:12:13). Both `Interrupt` inputs carry `reason`, `source` and `via`. Not fixed.
3. **A request denied by the person's own hook stays open (#727, point 1).** `PermissionRequest` 01:12:16.474, `Stop` 01:12:18.557, `idle_prompt` 01:13:18.730, with no key pressed. The row kept "Needs you: permission" through all of them, no Done showed, `/send` was refused, and at 01:13:16 a reminder said "Claude Code has waited 1 min to run a command" for a question that no longer existed. Esc at the idle prompt then turned the row to "Working", with no turn running. Not fixed.

For the fix #727 describes (a main session's `Stop` ends its own requests): a subagent's request names `agent_id` and the main session's does not, so the two can be told apart.

## Seen once, not explained

- Just after the sign-in, the Codex row read "Working · Status Limited" while Codex sat at an empty prompt; seconds later it read "Idle". Its hooks were not yet trusted.

## Left

- The Codex list of 2026-12-27, steps 1 to 7.
- Claude Code: right-click with the setting off and on; the multi-step question; Esc during a turn (#695).
- Real input, for the lead and the owner: the native menu's Copy and Paste, and a click on a notification.
