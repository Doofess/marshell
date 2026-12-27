# Right-click and permission questions live check (#370, #716, #715, #719)

- Date: 2026-12-27, 13:19 to 13:37 local time (UTC+2).
- Build: `simplify-app` at `dbaeaa6b` under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Harnesses: Codex CLI 0.180.0, not usable (finding 1). Claude Code not used. Antigravity not used (`agy --version` 1.6.4 afterwards).
- Home: scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `MARSHELL_CLAUDE_SETTINGS` and a short scratch `CODEX_HOME` with a copy of the Codex sign-in, which `stop` deleted. CDP on port 9333. Onboarding allowed Codex only.
- Data: a Node script that turns on mouse modes 1002, 1003, 1006 and bracketed paste and logs every input byte; a PowerShell 7 tab; test clipboard text only. The owner's clipboard was held in one process's memory and put back (same formats, same text).
- How it was driven: a small CDP client (right button, keys, `Runtime.evaluate`), the `webview` MCP server, emulated forced colors (not a real high-contrast theme). A `contextmenu` listener recorded `defaultPrevented` and then prevented, so no native menu opened. The window was minimized with the app's button and restored with `SW_SHOWNOACTIVATE`; it did not come to the front. Notifications were read from the Windows notification history.

## Part B was run with a stand-in, not with Codex

Codex could not sign in, so nothing below about permission questions was seen with a real harness. In its place a Node script, run from a folder that Marshell reads as the `@openai/codex` package, ran the installed `marshell-hook.exe` with Codex-shaped hook bodies (after `crates/core/tests/fixtures/codex/hooks/0.174.0`). Keys typed into its tab were only logged. This shows what Marshell does with those events and keys. It does not show what Codex sends or draws.

## Results

| Check | Result |
| --- | --- |
| #370: the fault shows without the fix | Pass. With the `holdRightButton` call commented out, one right-click sent `ESC[<2;44;15M` and `ESC[<2;44;15m` to the script. Undone; `git diff` empty. |
| #370: no right button reaches a program that reads the mouse | Pass. 11 right-clicks (still, moving 6, 8 and 12 px, over text, over a link and beside it, in the padding, on the bottom strip, at the right edge, during a left drag) sent no right-button report. The left drag was reported with its release. |
| #370: left, middle and wheel stay | Pass. Reports `0`, `1`, `64`, `65` arrived, also after the right-clicks. |
| #370: the menu opens | Pass for the event: `contextmenu` was not prevented by the app with the setting off. The native menu and its Copy and Paste: left to the lead. |
| #716: the row, keyboard alone and forced colors | Pass. Settings, Terminal, reached with Shift+Tab, Tab and Space. "Right-click pastes: on" and "off" announced; the switch and "On" read in emulated forced colors. |
| #716: off by default | Pass in the scratch home: off before the first change. An old `settings.json` without the field: not tried. |
| #716: on, one right-click pastes once | Pass. PowerShell: one line pasted once; three lines held at `>>` with no Enter. Script tab: one bracketed paste per click, two quick clicks two. Terminals open before the change took it at once. |
| #716: with text selected | Pass. Both tabs: the selection was copied and cleared, nothing pasted. |
| #716: the event and a theme change | Pass. Prevented by the app when on; after a change to the light theme still on and still pasting; off again, the event passed. |
| #370/#716 with the real Codex | Only its sign-in's API key field (not the prompt): off, three right-clicks left it empty; on, one right-click put the text in once. The prompt: left to the lead. |
| #715: answered at once, no card, `/v1/permissions` empty | Pass with the stand-in. The `permission` call returned in 31 to 43 ms with no output; `[]`; no card. |
| #715: the row and one notification | Pass with the stand-in. "Wants to Run Command", "Needs you: permission", one "sb needs you" toast. A second identical toast came 60 s later while the question stayed open (finding 5). |
| #715: asks in its own terminal at once | Left to the lead (real harness). |
| #715: nothing is typed while a question is open | Pass for `/send`, `/fill`, `/review`, `/paste-paths` and an attachment's `/paste`: each 409, nothing reached the tab. **Fail for `/input`**, which "Ask <agent> to fix them" uses (finding 2). |
| #719: arrows, Tab, a letter | Pass with the stand-in: the row stayed. |
| #719: Enter, Esc, a digit | Pass with the stand-in: plain "Working" within 1 s. After `PostToolUse` and `Stop`, "Done · ok" and one "sb is done" toast. No reminder toast after an answer. |
| #719: two requests open, one Enter | Pass with the stand-in: both ended, "Working". The same request sent again raised "needs you" with a new toast. |
| #719: the typing guard | Pass for `/send` while open; after an answer key, `/input` accepted. |
| #719: an administrator tab | Left to the lead (UAC). |
| Does Codex send `Stop` while it is really asking? | **Not answered.** Left to the lead. With the stand-in, a `Stop` sent during an open question left the row at "Wants to Run Command". |
| After a no | With the stand-in, Esc: "Working" for the 30 s watched, until an `Interrupt` event set Idle. How long a real Codex or Claude Code takes to send its next event: left to the lead. |
| The old fault: Done, then "Thinking" for minutes | Not tried (needs a real Codex). |
| Console | Pass: no CSP violation and no uncaught error. The five 409s are the refused calls above; one issue, "A form field element should have an id or name attribute". |

## Findings

1. **The owner's Codex sign-in no longer works.** `codex login status` says "Logged in using ChatGPT", but a turn fails with "Your access token could not be refreshed because your refresh token was already used. Please log out and sign in again." The copy was the real `auth.json` as it stood (last written 4 December), so the real Codex very likely fails the same way. Nothing wrote the real file. The owner needs `codex login`.
2. **`/v1/sessions/{tab}/input` types into a tab whose question is open.** With the row at "Wants to Run Command", the route took the text and the program received it. The review sheet's "Ask <agent> to fix them" goes this way (`askAgent` in `src/features/sessions/LiveApp.tsx`, then `sessions.input`; `input` in `crates/core/src/server/sessions.rs` has no `awaits_answer` check). The prompt names the branch and the files, so a letter or digit in it could answer the harness's dialog. Before #715 this route released the held request first. Not fixed.
3. **An answer by letter leaves the row.** As #719 asks, `y` and `n` changed nothing, and a digit typed after them counted as text until Enter. If Codex's dialog takes `y` or `p` as an answer (not seen here), the row says "Wants to Run Command" for the whole command. A question for the owner once a real Codex has been watched.
4. **Onboarding still promises cards.** "Cards for risky commands in Bypass. In other modes Antigravity asks in its terminal." (`src/features/onboarding/ConsentCard.tsx`, also the Agents section). #715 removed those cards. Not fixed.
5. **An open question is told twice.** The 60 s reminder (`ESCALATE_AFTER`, `crates/core/src/notify/engine.rs`) raises a second toast. That is the planned escalation, noted here because the check asked for exactly one.

## Left to the lead

The real Codex (after `codex login`; a fresh scratch, `live-check.ps1 start -CodexAuth -CodexHome <short path>`):

1. Allow Codex in onboarding, start it in Manual, choose "Trust all and continue".
2. Ask for one harmless write (`Set-Content out.txt hi`). See: its own dialog at once, the row "needs you", no card, one toast. Note which keys the dialog names.
3. Leave it open for 90 s; read `/v1/hook/events?tab=<id>` and quote any `Stop` with its time.
4. Ask for a command that runs about 60 s; answer by Enter, then by `y`; note the row each time.
5. Answer no by its key and by Esc; time the next event.
6. Watch for the old "Done", then "Thinking" fault; try to get two questions open.
7. Right-click in the prompt with the setting off (nothing typed) and on (typed once).

The real Claude Code (the owner signs it in under the scratch `CLAUDE_CONFIG_DIR`):

1. Allow Claude Code in onboarding; check the preview names the scratch settings file.
2. Start it, and right-click in the prompt several times, still and moving, with the setting off: the menu opens and nothing is pasted (needs real input). With it on: pasted once.
3. Manual mode, ask for a harmless command: it asks in its terminal at once, the row says so, `/v1/permissions` is empty.
4. Answer yes to a 60 s command by Enter and by a digit: "Working" at the key, then Done with one notification.
5. Answer no and Esc: how long after a no until Claude's next event?
6. Ask it to use a subagent that runs a command that asks: does the subagent's `PermissionRequest` carry `agent_id`?
7. Queue two prompts: after the first answer, how long until the row says "needs you" again?

Real input: the native menu's Copy and Paste with the setting off; a toast's banner and click.
