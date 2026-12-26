# Live check of #696: harness status with Codex and Antigravity

- **Date:** 2026-12-26. Times are UTC.
- **Build:** `simplify-app` at `52450175`, `pnpm tauri dev` through `live-check.ps1`.
- **Harnesses:** Codex CLI 0.180.0, Antigravity 1.6.4 (the same version after the turns). Claude Code 2.1.358 is installed and was not used.
- **Home:** scratch, `C:\lc-696`. No sign-in was copied. Antigravity was signed in all the same: a scratch `USERPROFILE` does not sign it out.
- **Data:** onboarding allowed Codex and Antigravity; Claude Code was skipped. All writes went into the scratch homes.
- **How driven:** the webview over CDP, with the window minimized so notifications could fire. No real input. Events read from `/v1/hook/events?tab=`, toasts from the Windows notification history.
- **State:** all eight checks were run, in several rounds. Checks 1, 2 and the rest of 8 ran last, after the owner signed Codex in to the second scratch `CODEX_HOME`. The real `~/.claude/settings.json` was not modified, and `~/.claude/projects` and `sessions` gained nothing from the check.

## Results

| # | Check | Result | What was seen |
| --- | --- | --- | --- |
| 1 | Codex launched from Marshell | pass, with finding 4 | "Thinking", "Wants to Run Command", "Done · ...", with a "Codex needs you" and a "Codex is done" toast. No "Status Limited" once the hooks ran. |
| 2 | Codex typed in a PowerShell tab | fail | Typed without `--no-daemon`, the row never showed Working or Done (finding 3). Typed with it, the whole path worked. |
| 3 | Antigravity 1.6.4 launched | fail at `52450175`, pass after #711 | Working: "Gemini Helium (High) · Thinking", "· Editing File". Done: "Gemini Helium (High) · Done", toast "Antigravity is done". Needs you: the row said "Waiting for You in the Terminal · Status Limited" and was listed under Needs you, but no Needs-you notification was raised (finding 1). |
| 4 | `/resume` between two conversations | pass | After picking the other one and sending a prompt, the row showed "Thinking" then "Done", and "Copy resume command" named the picked conversation. Both directions. |
| 5 | Esc, then `/resume` and a prompt | the tab does not follow | Recorded, not fixed (finding 2). |
| 6 | Marshell's own Resume of an Antigravity conversation | pass | First turn: "Gemini Helium (High) · Thinking", then "· Done". While the harness was still starting, the row said "Status Arrives with Hooks" and then "Working · Status Limited" for about 2 s. |
| 7 | #710, High contrast | pass | Settings, Terminal has no Contrast protection. 24-bit (60,60,60) text: drawn 60,60,60 on 36,36,36; High contrast On gave 129,129,129 on 0,0,0 at once; Off gave 60,60,60 again. |
| 8 | Console | pass | No CSP violation and no uncaught error, Codex turns included. One browser issue: a form field without an id or name. |

Not seen anywhere: notification sound, taskbar flash, and a click on a toast.

## Last round, after #711

- **Build:** `simplify-app` at `b24e9185` merged into the check's branch. Scratch `C:\lc-696b`, no sign-in copied.
- **Check 3, Needs you: pass.** With another tab selected and the window not in front, three file write prompts raised one "Antigravity needs you" toast each. The row said "Waiting for You in the Terminal", with no "Status Limited".
- **Done after the answer: pass.** The third prompt was answered without bringing its tab into view (the Enter went through the terminal's socket from the page): "Gemini Helium (High) · Done" and one "Antigravity is done" toast. The second was answered in its tab: the row said Done and no toast came, which fits the rule that a Done banner is for a tab out of view for over 30 s.
- **Esc on a permission prompt** (the first prompt, pressed by the check by mistake): Antigravity said "Interrupted", no hook event followed, and the row stayed "Editing File" until the next prompt. The same as finding 2.

## Codex 0.180.0, after the sign-in

Same app and scratch home (`C:\lc-696b`). The window was not in front; "toast" means an entry in the Windows notification history.

- **Hook trust:** `/hooks` showed every installed hook active. The check pressed no trust button, and whether one was pressed during the sign-in is not known.
- **Before the first hook** of a launched tab the row said "Idle · Status Limited", and "Working · Status Limited" for about 1 s as the first prompt went in. After the first hook it never did, and `status_note` stayed empty.
- **Launched, a plain turn:** "Thinking", then "Done · ok", one "Codex is done" toast.
- **Launched, two file writes that asked:** "Running Command", "Wants to Run Command" with a "Codex needs you" toast, an approval card, and after "Allow once" on the card, "Thinking". One prompt (`i.txt`) asked twice, then ended "Done · Created ..." with its toast. The other (`f.txt`) is finding 4.
- **Typed as `codex -s read-only -a on-request`:** finding 3.
- **Typed as `codex --no-daemon -s read-only -a on-request`:** "Thinking", "Running Command", "Wants to Run Command", "Thinking", "Done · Created `h.txt` containing `x`.", with both toasts. The row went from "Status Arrives with Hooks" straight to these.

Not seen: the banner on screen, its sound, the taskbar flash and a click on a toast.

## An ordinary minimize and restore

Run once at the end, with no viewport emulation set at any point since the grey window had been repaired. The app's own Minimize button was pressed (page 1200x780 before). While minimized the window's client area was 144x19. It was restored with `SW_SHOWNOACTIVATE`: client area 1200x780, `innerWidth` 1200, `innerHeight` 780, and the window did not come to the front. So an ordinary minimize and restore did not leave the page at 144x19. The grey window earlier in this check followed the check's own minimize with a viewport emulated over it; how that left the page small was not established.

## Findings

### 1. An Antigravity permission prompt raises no Needs-you notification

With the window unfocused and another tab selected, a file write prompt waited about 40 s. Done toasts fired in the same state; no Needs-you toast did. `PreToolUse` came at 20:44:27.796 and the row turned to "Waiting for You in the Terminal · Status Limited" 0.2 s later.

The likely cause, read from the source and not proven by a test: `follow()` in `crates/core/src/notify/engine.rs` (from line 617) matches a running row with a live status first and does not look at `attention`. The test `attention_is_ignored_on_a_hooked_row` pins that. A hooked Antigravity row gets its prompt only as limited attention.

The "· Status Limited" on that row is not the version gate: `status_note` was empty. `src/features/sessions/toRow.ts` adds it to any limited attention. It does break the check's "no Status Limited".

### 2. After Esc, the tab stays on the interrupted conversation

- In conversation B, a long prompt: `PreInvocation` at 20:47:36. Esc about 3 s later; Antigravity said "Interrupted".
- No hook event came after Esc: no `Stop`, no `PostInvocation`.
- The row stayed "Gemini Helium (High) · Thinking".
- `/resume` to conversation A and a prompt: `PreInvocation`, `PostInvocation` and `Stop` arrived for A. The row stayed "Thinking", showed no Done, and "Copy resume command" still named B.
- Closing the tab then warned "Antigravity may be mid-task in Marshell."

Whether a later turn recovers the tab was not tried.

### 3. A Codex typed in a tab shows no status

`codex -s read-only -a on-request`, typed in a PowerShell tab, started Codex's shared app-server daemon (`codex app-server ... --managed-daemon`, a child of the typed `codex`).

- The hooks ran (`SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Stop`) but their events carried **no tab id**: they are in `/v1/hook/events` without a tab, and the tab's own list stayed empty.
- The row said "Status Arrives with Hooks" (accessible name ending "Status limited") before, during and after the first turn, never "Thinking" or "Done".
- It turned to "Wants Your Attention" three times, at two turn ends and one approval, each with a "Codex needs you: Wants your attention" toast. A finished turn therefore reads as needing you. No approval card appeared.

`crates/core/src/profiles/detect.rs` (around line 2141) records that Codex's shared daemon gives hooks the wrong tab, which is why Marshell adds `--no-daemon` to the Codex it starts, and never to a line a person types. With `--no-daemon` typed, the same tab worked fully. Whether older Codex versions behave the same when typed was not checked.

The daemon outlived `/quit`. `codex app-server daemon stop` in the tab stopped the app-server; its `pid-update-loop` process stayed and was stopped by PID.

### 4. An approval left for about 36 s ends as Done, then stays on Thinking

In the launched tab, the card for `f.txt` was left unanswered.

- 21:45:27 `PermissionRequest`; the row said "Wants to Run Command".
- 21:46:04 Codex sent `Stop` while Marshell still held the request ("The write request is waiting for approval..."). The row said "Done · ..." and a "Codex is done" toast was raised, with the card still listed under Needs you.
- 21:46:46 "Allow once" on the card: the command ran and `f.txt` was written. One `PostToolUse` came and no further `Stop`.
- The row said "Thinking" for about 5 minutes, until the next turn's `Stop` set it to Done.

The cause is not established. It was seen once.

### Smaller observations

- History stayed empty after closing an Antigravity tab; its text names Claude Code only. Check 6 used the ended tab's Resume bar.
- The launched tab's badge said Manual while Antigravity started in its "auto" mode (its own new default).
