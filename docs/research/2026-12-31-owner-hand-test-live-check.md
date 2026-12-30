# Live check: the owner's hand test, the steps that need no mouse (2026-12-31)

**Build:** `11f076a7` (`fix-lost-edits-782`: `main`, #784 and the shell's half of #782), dev build, app started once, 00:14 to 00:44. Claude Code 2.1.358 (Fable 5.2, medium), Codex CLI 0.180.0 (GPT-6 Luna), Antigravity 1.6.4.
**Home:** a new `STACKADE_HOME` and user folders under this session's scratch (`<scratch>/lc-1231-1`); `STACKADE_CLAUDE_SETTINGS` and `CLAUDE_CONFIG_DIR` in the signed-in `lc-1228-1/cc`; `CODEX_HOME` in `lc-1228-cx`. Both sign-ins still worked. `live-check.ps1 restart` can't use the old `pids.json` from another worktree (it names the old checkout and `marshellHome`), so a new one was written by hand. No credential file was read or copied.
**How driven:** CDP through the `webview` server. The row's text was timed with a MutationObserver, hook events read from `/v1/hook/events`, screens from `/v1/sessions/{tab}/peek`, and each notification from the Windows toast history. `document.hasFocus` was replaced with a false-returning stand-in, since CDP emulates focus and no banner is sent to a focused window. The window was sent to the back without activating it; no desktop input, no clipboard.

## Results by the owner's step

| Step | Result | Seen |
| --- | --- | --- |
| 4. Claude Code asks | pass | Row "Wants to Run PowerShell", "Needs you: permission", 44 ms after `PermissionRequest` (2.3 s after the message was sent). Claude asked in its own terminal (yes / always / no). No card, `/v1/permissions` empty. The "Needs you" list had a jump button. One banner, "Claude Code needs you". |
| 5. Allow with Enter, another tab selected | pass | Row "Working" at once, for the whole minute; then "Done · ...". Exactly one "Claude Code is done" sent. Its click asks for `stackade://focus/<tab>` (foreground); the click itself needs a mouse, and a dev build registers no protocol. `check.txt` written. |
| 6. Esc halfway through a long answer | **fail (#695)** | Claude printed "Interrupted". Row "Thinking" at 1, 10, 30 and 60 s, and still over 8 minutes later; only the next message moved it. No banner. |
| 8. Codex asks | pass | Row "Wants to Run Command", "Needs you: permission", about 40 ms after the hook. Words: "Would you like to run the following command?" with a reason; keys `1. Yes, proceed (y)`, `2. Yes, and don't ask again ... (p)`, `3. No ... (esc)`, "Press enter to confirm or esc to cancel". No card. |
| 9a. Enter | pass | Row "Working" at once until the command ended, then "Done". One done banner. |
| 9b. `y` | **fail (#719)** | Codex ran the command, but the row stayed "Wants to Run Command", "Needs you: permission", for the whole minute. 60 s in, a banner said "Codex has waited 1 min to run a command" while the command was running. Then "Done". |
| 10. Esc | pass | Codex sends an `Interrupt` hook. The row was Idle (no words) within 1 s and stayed so for 60 s. Between the key and the hook it read "Working" for under 1 s. |
| 11. "Move to the list" 5 times | pass | Two of the five were pressed twice, 60 ms apart: the second press found the button disabled, so one move each. Every new Sidebar Shell answered a typed line. 10 tabs and 1 Sidebar Shell, and 11 `pwsh.exe` under the app: none unseen. The double press was made by script, not by a mouse. |
| 12. Overlapping text | **one defect** | 150 numbered lines in the Sidebar Shell and in a tab; fold and open, sidebar wider, Files pane open and shut, narrower viewport. The output reflowed with no overlap. But the tab's waiting prompt, long enough to wrap, was cut when the width changed (see Findings). The viewport was emulated; the real window was not resized. |

## Step 7 of the task: what StackADE notices of a wait (#785)

| What the harness waits on | Claude Code | Codex |
| --- | --- | --- |
| A permission | noticed: "Wants to Run PowerShell" | noticed: "Wants to Run Command" (but see 9b) |
| Its own question | noticed: "Has a Question", "Needs you: question" | **not noticed**: `request_user_input_async` (tried in Plan mode) queues "1 question, shift+left to answer"; row "Working", no banner |
| A plan, after `/plan` typed in a Manual tab | **not noticed**: the plan opens in Claude's side panel with "[ Start ] enter to start" and no `ExitPlanMode`; row "Done", banner "is done" | **not noticed**: "Implement this plan?" menu; row "Done", banner "Codex is done / Done" |
| A plan, tab started in Plan mode | noticed, vaguely: "Wants to Use a Tool", "Needs you: permission"; nothing says it is a plan | not tried |
| A folder to trust | **not noticed**: "Idle · Status Limited", no hook at all | not shown in this home. Its "Hooks need review" question: **not noticed**, "Idle · Status Limited" |
| A sign-in missing | **not noticed**: theme picker, then "Select login method"; row "Status Arrives with Hooks", "Status limited" | **not noticed**: "Sign in with ChatGPT" menu; same row |

- The sign-in runs were typed by hand in a plain shell with an empty config folder, so StackADE had no hooks there. A tab from the launcher with a signed-out harness was not tried.
- Antigravity, a new profile: its colour-scheme screen, then its Terms of Service screen, both with the row "Idle". Not noticed. The terms were not accepted, so no trust, sign-in, permission, question or plan was reached. No sign-in screen came before the terms; why was not established.

## Console

One error, four times: `Failed to load resource ... 404`, from folder lookups while a path that didn't exist was typed into the launcher.

## Findings

1. **Claude Code now says when Esc interrupts it (#695).** 2.1.358 sent an `Interrupt` hook on Esc mid-answer (seen in the older check's logging hooks in the same Claude home). StackADE installs 11 Claude hooks and `Interrupt` is not one; Codex's `hooks.json` has it. This answers the issue's open question.
2. **Esc at a plan approval leaves the row on "Working" (#695, another way in).** Still "Working" four minutes later and at the end of the run. "Needs you" cleared.
3. **`y` in Codex (#719)** keeps the tab on "Needs you" and sends a false "has waited 1 min" banner.
4. **Waits that go unsaid (#785):** Codex's question and plan, Claude's `/plan` side panel, folder trust, hooks review, sign-in, Antigravity's first-run screens. Several of them read "Done" or "Idle", so a person would not look.
5. **A wrapped prompt is cut on resize.** A tab's PowerShell prompt ended "...scratchpa" after the width changed and the rest (`d\lc-1231-1\home\StackADE>`) was gone, in the server's screen too. The next typed line was drawn far to the right of the cut prompt; its output and the next prompt were right. Seen on the Files pane opening and on later width changes. Cause not established. The narrower Sidebar Shell kept its prompt.
6. **Minor:** the Sidebar Shell button says "Hide the shell (Ctrl+Shift+S)", but the key only shows or focuses it (`src/lib/appShortcuts.ts`); the button itself folds it.

## Not covered

Anything needing a mouse (clicking a banner, a real double-click, resizing the window by its frame); a Codex typed in a tab (#714); an expired sign-in in a launcher tab; Antigravity past its terms.

## What changed outside the scratch

- `lc-1228-1/cc`: the StackADE skill, the new session and the trusted folder. Its logging hooks from the older check ran and appended to `lc-1228-1/hooks.log`.
- `lc-1228-cx`: 8 StackADE hook entries beside the old 8, hook trust ("Trust all and continue") and sessions.
- **Antigravity updated itself:** `agy --version` was 1.6.4 before and 1.6.6 after. A tab of it was opened once in this check.
- 15 dev notifications are in Windows' notification list, under PowerShell's name.
- `~/.claude/settings.json` kept its modified time.
