# Needs-you live check, part 3 of 3: Antigravity (spec #791)

- **Date:** 2027-01-01, from 14:00 (times are local).
- **Build:** `needs-you-762-785` at `cef8cc4d` (the code of `7959a24c`) under `pnpm tauri dev`, on Windows 11 Pro (10.0.26300). Antigravity CLI 1.6.7, "Gemini Helium (High)".
- **Home:** a new scratch `STACKADE_HOME` and user folders, signed in with `-AgyAuth`. StackADE's Antigravity hooks and status line were set up through onboarding, into the scratch home. No `AGY_CLI_*` variable was set by the check; a tab held `AGY_CLI_OSC7501=on` and `AGY_CLI_OSC7501_MESSAGES=brief`, which StackADE sets.
- **How it was driven:** the webview over CDP. A second CDP client recorded the OSC 7501 reports from the pty frames (their message dropped) and the rows as they changed. Banners were read from Windows' notification history with `document.hasFocus` stubbed to false. The dev window was sent behind the others without being activated.

## Results

### Folder trust

| Start | Result | What was seen |
| --- | --- | --- |
| Launched | pass | "Needs Permission", one banner, one reminder at 60 s ("has waited 1 min for permission"). Yes: Idle within 0.1 s. |
| `agy` typed in PowerShell | pass | The same: one banner, one reminder. Yes ends it. |
| Typed, tab not selected | pass | The same, on the unselected row. |
| No, exit | pass | The wait goes and the row is "PowerShell 7" again. |

On the first start of all, the colour screen said "Has a Question" with one banner and one reminder ("for an answer"), and the terms screen kept it; the folder question that followed came as "Needs Permission" with a banner and a reminder of its own. The data-use box was left unchecked.

### A typed `agy`: process start to first report

228, 225, 246 and 232 ms in four typed launches in untrusted folders (first report: `blocked`, `permission`). **Pass:** the 100 ms bound is a minimum (under it the trust question would be lost). The first screens showed each time.

### A plain turn and permissions (default mode)

| Check | Result | What was seen |
| --- | --- | --- |
| Plain turn | pass | "Thinking", then "Done", one Done banner. |
| Permission, yes | pass | "Needs Permission", one banner, one reminder at 60 s. Working at once, then Done with one Done banner. |
| Permission, no | pass | Idle, no Done, one banner, no reminder. |
| Permission, Esc | pass | The same. |

No wait said "Done" just before it or beside it.

### Its question, and a plan to review

| Check | Result | What was seen |
| --- | --- | --- |
| Question, answered | pass | "Has a Question", one banner, one reminder at 60 s. Working on Enter, then one Done banner. |
| Question, skipped (Esc) | pass | One banner. The turn goes on and ends with one Done banner. |
| Plan (`/plan` mid-session), approved | pass | "Has a Plan to Approve", no "Done" before it, one banner, one reminder ("for you to approve its plan"). Shift+A in `/artifact` ends it. A file permission and the walkthrough ("Needs Permission", as `docs/PLAN.md` says) followed, then one Done banner. |
| Plan, rejected | pass | The same row and banner. The wait stayed after the first of two files was rejected and ended with the second; one Done banner. Rejected inside a minute, so no reminder. |

### A subagent's permission, after its parent's turn ended

| Check | Result | What was seen |
| --- | --- | --- |
| Yes (Ctrl+K) | pass | "Needs Permission" with no "Done" before it, one banner. "Waiting for Subagents", "Thinking", "Done", one Done banner. |
| No (option 2 in the subagent's panel, Alt+J) | pass | "Done" 0.2 s after the reports, one Done banner. |
| Esc | no such answer in 1.6.7; row correct | In the main view and in the subagent's panel Esc leaves the request open, and the row keeps "Needs Permission". When Antigravity gave up on it: "Waiting for Subagents", "Thinking", "Done", one Done banner. |

- Antigravity 1.6.7 withdraws a subagent's permission after 60 s ("the permission prompt timed out"); a main agent's permission was still open a little over a minute after it showed. So a subagent's wait ended 59.2 to 59.6 s after its report each time it was not answered, and **no one-minute reminder was seen for one**.

### Esc right after sending, mid-reply, during a command

| Esc pressed | Result | What was seen |
| --- | --- | --- |
| 0.4 s after the turn's first report | pass | Idle, still so 45 s later. No banner. |
| Mid-reply, with text on screen | pass | Idle, still so 40 s later. No banner. |
| 7 s into a 40 s command | pass | Idle, still so 47 s later, past the command's own length. No Done banner. |
| Then `/clear` in the same tab | pass | The row followed: a plain turn reached "Done" (one banner), then a permission showed and ended in "Done". |

### Ctrl+C on a highlight, and "Mouse copies and pastes"

On a marker typed in Antigravity's composer (Antigravity 1.6.7 does not read the mouse), compared and never printed.

| Setting | Result | What was seen |
| --- | --- | --- |
| Off (default) | pass | Letting go copies nothing. Ctrl+C copies, clears the highlight, the draft stays. Ctrl+V pastes it into a PowerShell tab. |
| On | pass | Letting go copies. Ctrl+C copies too. A right-click pastes into the PowerShell tab. |

The drags and the right-click were synthesized mouse events in the webview; the keys went through CDP.

## Record points

For these, after the checks above, a recorder group was added to the scratch `hooks.json` (`Stop` only) and a wrapper put in front of StackADE's status line. Only state fields were kept. A new `agy` session was started to load them.

- **`Stop` with a command still running in the background:** `fullyIdle: false`, and the status line said `idle` with one task. No `done` report then. About 41 s after that `Stop`, when the command ended, Antigravity woke, replied, sent `Stop` with `fullyIdle: true` and then `done`. **The row said "Done" about 2 s after the first `Stop`, while the command still ran, with a Done banner; then "Thinking", "Done" and a second banner.**
- **A subagent working on after its parent's `Stop`:** the same two Dones and two banners. The parent's `Stop` said `fullyIdle: false`; one `done` report came, when all had ended.
- **Typing (not sending) while the subagent worked on:** no report, no `idle`. The final `done` came.
- **The real status line** sent `agent_state: "reviewing"` with `artifact_count: 1` on a plan to review.
- **A plan turn whose `Stop` says `fullyIdle: false`:** not reproduced (the one recorded said `true`).
- **`blocked` a second time after a review was left:** not reproduced. Leaving `/artifact` with Esc sent no report and the row kept "Has a Plan to Approve"; the next message gave `working`, then `done`, and no `blocked`.
- **A no and an Esc on a subagent's permission:** in the table above.
- **Not tried:** a missing sign-in; reading the processes of an administrator tab.

## Seen beside the check

- A banner names the tab by the folder it started in, while its row shows the folder it is in now (a PowerShell tab that had `cd`'d before `agy`). Not compared with `main`.
- The plan wait's spoken state is "Needs you: permission", beside "Has a Plan to Approve" in the row's name.

- The launched tab's header said "Manual" while Antigravity itself opened in "auto" mode; Shift+Tab was pressed to reach its default mode. Not compared with `main`.

## Left to the lead

- Highlighting, right-click and Ctrl+C with a real mouse and keyboard.
- The banners' look and a click on one; pasting into another program's window.
- An administrator tab.

## Stop

All 31 recorded processes stopped by PID, the three Antigravity sessions among them. The two sign-in copies were deleted. `~/.claude/settings.json` kept its modified time (12:39:19), and `agy --version` said 1.6.7 before and after. The owner's installed StackADE kept running.
