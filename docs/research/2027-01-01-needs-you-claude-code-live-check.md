# Needs-you live check, part 1 of 3: Claude Code, the waiting row, shell tabs, copying (spec #791)

- **Date:** 2027-01-01, from 12:00 (times are local).
- **Build:** `needs-you-762-785` at `7959a24c` under `pnpm tauri dev`, on Windows 11. Claude Code 2.1.358, Sonnet 5.6.
- **Home:** a scratch `STACKADE_HOME` and user folders; Claude Code's config folder and settings file were a signed-in test home.
- **Data:** scratch project folders only; prompts asked for empty files, short commands and short questions. The clipboard got marker texts of the check's own.
- **How it was driven:** the webview over CDP (keys, synthesized mouse events, emulated media and viewport). Banners were read from Windows' notification history, hook bodies from an extra logging hook in the test home. Rows were read from the page; Claude Code's raw status reports (`working`, `idle`) were not captured. `document.hasFocus` was stubbed to false while banners were counted, and the dev window stayed in the background.

**No point failed.**

## Results

| Check | Result | What was seen |
| --- | --- | --- |
| The spec end to end (#802), a Claude Code permission | pass | Tab not on screen: row pulses and says "Wants to Run PowerShell", one banner, one reminder at 60 s; Ctrl+Shift+N goes there; Enter ends the wait at once; one Done banner; nothing above the list; a highlight copied with Ctrl+C pastes into a PowerShell tab. |
| Folder trust, launched, tab not on screen (#795) | pass | "Needs Permission" in about 2 s, one banner. Ctrl+Shift+N, arrow and Enter answer it. |
| Folder trust, `claude` typed in PowerShell, tab not on screen | pass | "Needs Permission", one banner, one reminder at 60 s. |
| A question (#797) | pass | "Has a Question", one banner, one reminder at 60 s ("has waited 1 min for an answer"); answered, then one Done banner. |
| A plan to approve (#797); Esc at the approval | pass | "Has a Plan to Approve", one banner, one reminder at 60 s ("for you to approve its plan"). After Esc the row is Idle. |
| Esc right after sending, mid-reply, during a command (#796) | pass | Idle within about 1 s, stays so for 30 s, no banner. |
| A plain turn reaches Done, told once | pass | One banner. |
| The plan panel (#798): `/plan`, comment, Esc, ✕ | pass | 126 columns, full-screen. "Has a Plan to Start", one banner and one reminder, never a Done banner while it waits. A comment leads to one new wait and banner. Esc from the prompt box closes the panel and the row says Done. Esc from the panel's comment field and a click on ✕ behave as `docs/PLAN.md`'s known limits say. |
| Start | pass | Enter on the empty prompt box starts the plan: the row goes on to "Wants to Run PowerShell", then one Done banner. |
| A plan asked for in plain words | pass | "Has a Plan to Start", one banner. The panel had been closed with Esc in the turn before and did not reopen: only "→ for plan" showed under the prompt, while the row and Claude's reply said the plan waits. |
| A turn that plans and carries out, then ticks the step | known limit | A command, then an edit of the plan: the row says "Has a Plan to Start", one banner, as `docs/PLAN.md`'s known limits say. |
| Where the keyboard is with the panel open (record) | recorded | In Claude's prompt box. Text sent to the tab's input route landed there and did not press "[ Start ]". |
| A comment that runs a command, then changes the plan (record) | recorded, pass | The plan waits again with one banner. |
| An "ask" rule on Edit, an edit to the panel's plan (record) | recorded | "Wants to Edit File", one banner. `tool_input` is identical in `PreToolUse`, `PermissionRequest` and `PostToolUse`. `PermissionRequest` has no `tool_use_id`; `PostToolUse` adds `tool_response`, `tool_use_id` and `duration_ms`. |
| Does Claude Code tick steps off by itself (record) | recorded | Not in the run after Start: no edit of the plan file in that turn. It ticked when asked. |
| Plan, then Esc, with a long background `sleep` | pass | The row says "Has a Plan to Start", not Working, while the panel is open; one banner. Esc: panel closed, row Done, no banner. When the command ended, Claude Code started a turn of its own: one Done banner. |
| Esc while another slow `Stop` hook runs (record) | recorded, pass | A 10 s `Stop` hook in the project. Row: "Has a Plan to Start" (12:26:41.96), Done (42.27, the Esc), "Has a Plan to Start" again (42.35); Claude Code sends the `Interrupt` hook at 42.69. The panel stays. By `docs/PLAN.md`'s Esc rule the wait only comes back on Claude Code's own `idle`, so that followed. One banner in all. |
| Two subagents asking at once (record) | recorded | Both `PermissionRequest`s came within 0.5 s, before either was answered; nothing is reported when the second prompt takes the screen. Two banners, about 4 s apart, both before any answer. After a yes to the first, the row stayed on "Wants to Run PowerShell" for the second. A No was not tried. |
| A command ends in a PowerShell or Git Bash tab that isn't selected (#800) | pass | "Command Finished", pulse in the shell's colour, no banner. Selecting clears it (Git Bash then shows "Last Command Failed (Exit 1)"), also under an expanded side pane and at 700 px (emulated). One that ends in the selected tab raises nothing. |
| A bell while a command runs | pass | "Wants Your Attention", one banner; "Command Finished" when the command ends. The reminder still comes a minute after the bell and the row says the bell again later, as `docs/PLAN.md` says of a call nobody saw. |
| The look (#801, #802): dark and light, selected or not, folded rail | pass | A 3 s pulse, alpha 0.03 to 0.12; no badge or time on a waiting row. A selected harness tab's wait still pulses. |
| Muted; reduced motion | pass | A steady 12% tint, row and rail; the muted row says so. |
| Forced colors (emulated) | pass | A steady bar at the row's start, list and rail. |
| Ctrl+Shift+N with a scrolling list (#802) | pass | Two waits: it goes to the older one, on the later tab. From out of view, the row lands just clear of the edge fade, in the list and in the rail. |
| Pulse pauses while the window is hidden or minimized (#801) | left to the lead | Under CDP the page stays "visible" with the window minimized. |
| Copying off, PowerShell and Claude Code (#792) | pass | Letting go copies nothing and the highlight stays; Ctrl+C copies it and the program gets nothing; pasted with Ctrl+V into a PowerShell and a Git Bash tab. Ctrl+Insert copies it too. A right-click is left to the menu. |
| Ctrl+C held (synthesized key repeats); Ctrl+C with no highlight | pass | The repeats after the copy did not stop the running command; a fresh Ctrl+C did. |
| A highlight over lines the program then redraws | pass | Ctrl+C gives the text as it was at release. |
| Copying on: PowerShell and Claude Code | pass | Letting go copies; Ctrl+C on the highlight copies too; right-click pastes (seen in Git Bash and Claude Code); blank cells leave the clipboard alone (Git Bash). In Claude Code a plain drag stays Claude's own, Shift+drag copies. Takes effect at once. |
| The setting's name and help, forced colors (#794) | pass | "Mouse copies and pastes", its help text, and the switch's state is visible in forced colors. |

## Left to the lead, with the owner

- Real mouse: the 8 s hold, a real drag and right-click menu, the clipboard held by another program, paste into another program, a copy with a browser page open.
- A screenshot with Ctrl+V and Alt+V in Claude Code.
- The pulse by eye; its pause while the window is hidden or minimized.
- That looking at a tab with the window in front clears its bell (the check's window was in the background).
- Banner click, tray and taskbar count.
- Known limit to tell: Claude Code typed in Command Prompt or a WSL shell shows no trust question.

**Not run:**

- Copying a highlight out of Git Bash, setting off and on (Git Bash was only pasted into).
- Whether Claude Code reports `working` while the panel is open with a background `sleep`: this record point is unanswered.
- A failed turn followed by `/clear` (it needs the network off).

## Observations

1. **Wording for screen readers:** a "Needs Permission" wait is spoken "Needs you: question", and the plan waits "Needs you: permission" (for example "... Needs Permission. Claude, Needs you: question.").
2. **Two subagents, two banners** before the person has answered anything (table above). The lead judges whether that is "comes once".

## Hook bodies

Whole bodies, ids, paths and names stood in.

### A tool (PermissionRequest)

```json
{
 "session_id": "<session_id>",
 "transcript_path": "<transcript_path>",
 "cwd": "<cwd>",
 "scratchpad_dir": "<scratchpad_dir>",
 "prompt_id": "<prompt_id>",
 "permission_mode": "default",
 "effort": {
  "level": "medium"
 },
 "model": "claude-sonnet-5-6",
 "context_window": {
  "context_window_size": 1000000
 },
 "hook_event_name": "PermissionRequest",
 "tool_name": "PowerShell",
 "tool_input": {
  "command": "New-Item -ItemType File -Path lc-e2e.txt"
 },
 "permission_suggestions": [
  {
   "type": "addDirectories",
   "directories": [
    "<path>"
   ],
   "destination": "session"
  },
  {
   "type": "setMode",
   "mode": "acceptEdits",
   "destination": "session"
  }
 ]
}
```

### A plan to approve (PermissionRequest)

```json
{
 "session_id": "<session_id>",
 "transcript_path": "<transcript_path>",
 "cwd": "<cwd>",
 "scratchpad_dir": "<scratchpad_dir>",
 "prompt_id": "<prompt_id>",
 "permission_mode": "plan",
 "effort": {
  "level": "medium"
 },
 "model": "claude-sonnet-5-6",
 "context_window": {
  "context_window_size": 1000000
 },
 "hook_event_name": "PermissionRequest",
 "tool_name": "ExitPlanMode",
 "tool_input": {
  "plan": "**Context:** add empty `notes.txt` to `proj`; me, one step: create it if absent (never overwrite).\n**Verify:** file exists, size 0. Unresolved questions: none.\n",
  "planFilePath": "<planFilePath>"
 }
}
```

### A question (PermissionRequest)

```json
{
 "session_id": "<session_id>",
 "transcript_path": "<transcript_path>",
 "cwd": "<cwd>",
 "scratchpad_dir": "<scratchpad_dir>",
 "prompt_id": "<prompt_id>",
 "permission_mode": "default",
 "effort": {
  "level": "medium"
 },
 "model": "claude-sonnet-5-6",
 "context_window": {
  "context_window_size": 1000000
 },
 "hook_event_name": "PermissionRequest",
 "tool_name": "AskUserQuestion",
 "tool_input": {
  "questions": [
   {
    "question": "Tabs or spaces?",
    "header": "Indentation",
    "options": [
     {
      "label": "Tabs",
      "description": "Indent with tab characters."
     },
     {
      "label": "Spaces",
      "description": "Indent with space characters."
     }
    ],
    "multiSelect": false
   }
  ]
 }
}
```

### An Edit to the panel's plan (PermissionRequest)

```json
{
 "session_id": "<session_id>",
 "transcript_path": "<transcript_path>",
 "cwd": "<cwd>",
 "scratchpad_dir": "<scratchpad_dir>",
 "prompt_id": "<prompt_id>",
 "permission_mode": "default",
 "effort": {
  "level": "medium"
 },
 "model": "claude-sonnet-5-6",
 "context_window": {
  "context_window_size": 1000000
 },
 "hook_event_name": "PermissionRequest",
 "tool_name": "Edit",
 "tool_input": {
  "file_path": "<file_path>",
  "old_string": "Unresolved questions: none.\n",
  "new_string": "Unresolved questions: none.\n3. Year (from `Get-Date -Format yyyy`): 2027.\n",
  "replace_all": false
 }
}
```

### An Edit to the panel's plan (PostToolUse)

```json
{
 "session_id": "<session_id>",
 "transcript_path": "<transcript_path>",
 "cwd": "<cwd>",
 "scratchpad_dir": "<scratchpad_dir>",
 "prompt_id": "<prompt_id>",
 "permission_mode": "default",
 "effort": {
  "level": "medium"
 },
 "model": "claude-sonnet-5-6",
 "context_window": {
  "context_window_size": 1000000
 },
 "hook_event_name": "PostToolUse",
 "tool_name": "Edit",
 "tool_input": {
  "file_path": "<file_path>",
  "old_string": "Unresolved questions: none.\n",
  "new_string": "Unresolved questions: none.\n3. Year (from `Get-Date -Format yyyy`): 2027.\n",
  "replace_all": false
 },
 "tool_response": {
  "filePath": "<filePath>",
  "oldString": "Unresolved questions: none.\n",
  "newString": "Unresolved questions: none.\n3. Year (from `Get-Date -Format yyyy`): 2027.\n",
  "originalFile": "# Plan: create empty seven.txt\n\n1. Me (no agent, trivial): create empty `seven.txt` in the current `trust-b` folder; if one already exists, leave it untouched.\n2. Me: confirm it exists and note its size. Unresolved questions: none.\n",
  "structuredPatch": [
   {
    "oldStart": 2,
    "oldLines": 3,
    "newStart": 2,
    "newLines": 4,
    "lines": [
     " ",
     " 1. Me (no agent, trivial): create empty `seven.txt` in the current `trust-b` folder; if one already exists, leave it untouched.",
     " 2. Me: confirm it exists and note its size. Unresolved questions: none.",
     "+3. Year (from `Get-Date -Format yyyy`): 2027."
    ]
   }
  ],
  "userModified": false,
  "replaceAll": false
 },
 "tool_use_id": "<tool_use_id>",
 "duration_ms": 55
}
```
