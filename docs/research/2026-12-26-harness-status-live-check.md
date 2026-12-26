# Live check of #696: harness status with Codex and Antigravity

- **Date:** 2026-12-26. Times are UTC.
- **Build:** `simplify-app` at `52450175`, `pnpm tauri dev` through `live-check.ps1`.
- **Harnesses:** Codex CLI 0.180.0, Antigravity 1.6.4 (the same version after the turns). Claude Code 2.1.358 is installed and was not used.
- **Home:** scratch, `C:\lc-696`. No sign-in was copied. Antigravity was signed in all the same: a scratch `USERPROFILE` does not sign it out.
- **Data:** onboarding allowed Codex and Antigravity; Claude Code was skipped. All writes went into the scratch homes.
- **How driven:** the webview over CDP, with the window minimized so notifications could fire. No real input. Events read from `/v1/hook/events?tab=`, toasts from the Windows notification history.
- **State:** checks 1 and 2 were not run. The owner closed the app before signing in to Codex. The real `~/.claude/settings.json` was not modified, and `~/.claude/projects` and `sessions` gained nothing from the check.

## Results

| # | Check | Result | What was seen |
| --- | --- | --- | --- |
| 1 | Codex launched from Marshell | not seen | Codex shows its sign-in screen. Before any hook ran or was trusted, the row said "Status Arrives with Hooks", then "Working · Status Limited" and "Idle · Status Limited". This says nothing yet about #690. |
| 2 | Codex typed in a PowerShell tab | not seen | Needs the same sign-in. |
| 3 | Antigravity 1.6.4 launched | fail | Working: "Gemini Helium (High) · Thinking", "· Editing File". Done: "Gemini Helium (High) · Done", toast "Antigravity is done". Needs you: the row said "Waiting for You in the Terminal · Status Limited" and was listed under Needs you, but no Needs-you notification was raised (finding 1). |
| 4 | `/resume` between two conversations | pass | After picking the other one and sending a prompt, the row showed "Thinking" then "Done", and "Copy resume command" named the picked conversation. Both directions. |
| 5 | Esc, then `/resume` and a prompt | the tab does not follow | Recorded, not fixed (finding 2). |
| 6 | Marshell's own Resume of an Antigravity conversation | pass | First turn: "Gemini Helium (High) · Thinking", then "· Done". While the harness was still starting, the row said "Status Arrives with Hooks" and then "Working · Status Limited" for about 2 s. |
| 7 | #710, High contrast | pass | Settings, Terminal has no Contrast protection. 24-bit (60,60,60) text: drawn 60,60,60 on 36,36,36; High contrast On gave 129,129,129 on 0,0,0 at once; Off gave 60,60,60 again. |
| 8 | Console | pass so far | No CSP violation and no uncaught error. One browser issue: a form field without an id or name (count 21). Codex turns are not covered yet. |

Not seen anywhere: notification sound, taskbar flash, and a click on a toast.

## Last round, after #711

- **Build:** `simplify-app` at `b24e9185` merged into the check's branch. Scratch `C:\lc-696b`, no sign-in copied.
- **Check 3, Needs you: pass.** With another tab selected and the window not in front, three file write prompts raised one "Antigravity needs you" toast each. The row said "Waiting for You in the Terminal", with no "Status Limited".
- **Done after the answer: pass.** The third prompt was answered without bringing its tab into view (the Enter went through the terminal's socket from the page): "Gemini Helium (High) · Done" and one "Antigravity is done" toast. The second was answered in its tab: the row said Done and no toast came, which fits the rule that a Done banner is for a tab out of view for over 30 s.
- **Esc on a permission prompt** (the first prompt, pressed by the check by mistake): Antigravity said "Interrupted", no hook event followed, and the row stayed "Editing File" until the next prompt. The same as finding 2.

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

### Smaller observations

- History stayed empty after closing an Antigravity tab; its text names Claude Code only. Check 6 used the ended tab's Resume bar.
- The launched tab's badge said Manual while Antigravity started in its "auto" mode (its own new default).
