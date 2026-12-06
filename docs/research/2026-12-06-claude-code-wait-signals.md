# Claude Code: which signal says the session waits on the person, and which says the wait ended

- **Date:** 2026-12-06.
- **Branch:** `research-wait-signals-claude`.
- **For:** slice 6aa-2b (issue #238), `docs/PLAN.md` §9 decision 20: the permission hook goes, and a report-only signal takes its place.
- **Versions:** this PC runs Claude Code **2.1.337** (`claude --version` printed `2.1.337 (Claude Code)`). The docs read below are the live pages of 2026-12-06 and the changelog's newest entry is 2.1.337 (December 4, 2026), so each "documented" row holds for 2.1.337. Version gates are named where the changelog gives them.
- **Not done:** Claude Code was not run against any config folder, so nothing below was observed live. Every behavior is **documented** unless it says **this PC**.

## Answer

1. **The wait starts** at the `PermissionRequest` hook event, which Claude Code runs the moment it is about to ask. `Notification` with `notification_type: "permission_prompt"` is the same signal late: it fires only after the prompt has waited about six seconds with no typing, and is not sent at all when you answer sooner. Marshell already installs `Notification`, so it already has the late signal.
2. **The wait ends** with no dedicated event. The signals are `PostToolUse` (approved, ran), `PostToolUseFailure` (approved, ran, failed), the next `PreToolUse`, `Stop` (turn ended) and `UserPromptSubmit` (the person typed next). A denial at the prompt fires **no** hook, and an interrupt fires none either (`Stop` is skipped on a user interrupt). The `idle_prompt` notification, about 60 s after the last response, is the only backstop. Marshell's fold already uses it for that.
3. **A report-only `PermissionRequest` hook is safe by the docs:** exit 0 with empty stdout means "no decision to report", and the normal permission flow runs, so the person's prompt stays. Exit 2 is not read as a decision on this event.
4. **A failing, timed-out or missing hook carries on** for every event Marshell uses, unless the entry sets `onFailure: "block"` (v2.1.295+). On `PermissionRequest` a failure then denies. Marshell's entries are exec form with no `onFailure`, so a missing bridge never blocks.
5. **Modes:** only `default`, `acceptEdits` and `plan` (for `ExitPlanMode` and what plan mode doesn't allow) prompt routinely. `auto` and `bypassPermissions` prompt only for the listed exceptions, and `dontAsk` never prompts. Where there is no prompt there is no `PermissionRequest` and no `permission_prompt`.

## Candidates, one by one

Source for all rows unless another is named: [hooks reference](https://code.claude.com/docs/en/hooks.md), fetched 2026-12-06 (sections Notification, PermissionRequest, PermissionDenied, PreToolUse, PostToolUse, PostToolUseFailure, Stop, Exit code output, Block the action when a hook fails).

| Event | Fires at the permission prompt? | Report-only hook leaves the prompt alone? | Signals the wait's end? |
|---|---|---|---|
| `PermissionRequest` | **Yes, at once.** "Runs when Claude Code is about to ask you for permission to use a tool." It also runs where a call would be auto-denied because nobody can prompt (`-p`). It does not run for a sandboxed command's network request, and it does not run for `EndConversation`. Matches on tool name. Input: common fields (`session_id`, `transcript_path`, `cwd`, `permission_mode`), `hook_event_name`, `tool_name`, `tool_input`, optional `permission_suggestions` and `mcp_server`, no `tool_use_id`. Added in **2.0.45** (changelog); `-p` support fixed in **2.1.268**. | **Yes.** "Exit code 0 with no output means the hook has no decision to report, so the tool call continues through the normal permission flow" (PreToolUse section's wording, the exit-0 rule is general). The page states it for PreToolUse, not in a PermissionRequest-only sentence: **inferred for this event**. Exit 2 "isn't read as a decision". | No. It reports the start only. |
| `Notification` | **Yes, late.** Matcher `permission_prompt`: "Claude needs you to approve a tool use or a sandboxed command's network request, and the prompt has waited about six seconds". In a terminal session the timer starts when the prompt appears and **each keystroke defers it**. In sessions hosted through the Agent SDK `canUseTool` (Claude Desktop, VS Code) it fires after about six seconds, no deferral, and is skipped if you or a PermissionRequest hook answered sooner. `CLAUDE_CODE_DISABLE_PERMISSION_PROMPT_NOTIFY_HOOKS=1` turns it off there. Network-request prompts need **2.1.246+**; hosted sessions fired it from **2.1.233**. | **Yes.** Notification hooks "can't block or modify notifications". Exit code and stderr are ignored, so no exit code can affect the prompt. | No. |
| `PreToolUse` | **No.** It runs before every tool call, "whether or not it needs permission", and before the permission decision. It says a tool is about to run, not that a prompt is up. It also fires before a call a deny rule or the person then refuses. | Yes with exit 0 and no output. Exit 2 blocks the call, so a bridge must never exit 2 here. | Only as a later hint: the next `PreToolUse` shows the turn went on. |
| `PostToolUse` | No. Runs after a tool call succeeds. | Exit 2 only shows stderr to Claude, never blocks. | **Yes for an approved call that ran and succeeded.** `duration_ms` on the failure event excludes prompt time, so no wait length arrives. |
| `PostToolUseFailure` | No. Runs when a tool that **started** fails. Has `error`, `is_interrupt`, `duration_ms`. | Same as `PostToolUse`. | **Yes for an approved call that failed.** It does **not** fire for "a permission denial", and "cancelling a running tool does not fire this hook". Marshell does not install it today. |
| `PermissionDenied` | No. Fires "when auto mode denies a tool call". "The hook doesn't run when you deny a permission dialog, when a PreToolUse hook blocks a call, or when a deny rule matches." Added **2.1.89**. | Exit code and stderr ignored. | Not for a person's denial. |
| `Stop` | No. Runs when the main agent finishes responding. "Does not run if the stoppage occurred due to a user interrupt." API errors fire `StopFailure` instead. | Exit 2 would make Claude keep working: a bridge must not exit 2. | **Yes, when a turn ends normally**, after any denial or approval. Not after an interrupt. |
| `UserPromptSubmit` | No. | Exit 2 blocks the prompt. | **Yes as a late signal:** the person typed a new prompt, so any wait is over. |
| `Elicitation`, `Notification` types `elicitation_dialog`, `elicitation_url_dialog` | An MCP server's form or URL request. `Elicitation` fires at once, the notifications after about six seconds of no typing. Not a tool permission. | `Elicitation` exit 2 declines the request: do not use it. | `ElicitationResult` and the `elicitation_response` notification say the answer went back. |
| `Notification` type `idle_prompt` | No. About 60 s after Claude finished responding with no typing since, and only when no background agent still runs. | Yes (ignored). | A backstop only: it reaches a turn that was interrupted and never got a `Stop`. Marshell's `fold_event` already treats it so. |
| `Notification` type `agent_needs_input` | A background session waits (agent view open), a teammate's terminal setup question, or auto mode's classifier-billing notice, after about six seconds of no typing. | Yes. | `agent_completed` is for finish, not for an answer. |

Anything newer: the hooks page lists 34 events on 2026-12-06 and none is a "waiting" or "permission resolved" event. The nearest are `PermissionDenied` (auto mode only), `PostToolBatch` (after a batch of parallel calls resolves, can block with exit 2), `MessageDisplay`, `TeammateIdle`, and the `Notification` types above. Searched: the hooks page for "wait", "idle", "resolved", "interrupt", and the changelog for `permission_prompt`, `PermissionRequest`, `Notification`, `PermissionDenied`. **No wait-end event was found.**

Other signals not read here: Claude Code's `--permission-prompt-tool` and the Agent SDK `canUseTool` callback are host-side channels for `-p` or SDK runs, not for an interactive terminal session, so they do not fit Marshell's PTY sessions. The transcript file (`transcript_path`) could show a tool result for a denial, but this note did not check its format, so that is **not verified**.

## What Marshell installs today (this PC, repository at origin/main 725a5792)

- `crates/core/src/agents/claude/hooks.rs`: `STATUS_EVENTS` is `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Notification`, `Stop`, `StopFailure`, `SubagentStart`, `SubagentStop`, `SessionEnd`. Each entry is exec form (`command` is the bridge path, `args` `["event","--agent","claude","--tag","mshl1"]`), `timeout` 5 s (2 s for `SessionEnd`), no `onFailure`.
- The held permission hook is a separate `PermissionRequest` entry with `args` starting `permission` and `timeout` 600. That is the entry 6aa-2b removes.
- `crates/core/src/agents/claude/status.rs` `fold_event` already maps `PermissionRequest` and `Notification/permission_prompt` to `NeedsPermission`, `PostToolUse`/`PostToolBatch` back to Working, `idle_prompt` to Idle for a turn left busy, and a `PreToolUse` of `AskUserQuestion` to `NeedsQuestion`.
- The 2026-10-19 live checks (`2026-10-19-claude-hooks-install-live-check.md`, `2026-10-19-claude-live-status-live-check.md`, on Claude Code 2.1.303) saw `SessionStart`, `UserPromptSubmit` and `Stop` reach the bridge and the row go Idle, Working, Done. **Neither exercised a permission prompt**, so neither confirms the timings above. `2026-10-23-claude-code-setup.md` records the PreToolUse deny rule and the Git Bash shell-form rule, which this note's failure section builds on.

## Where this changes what the repo assumes

- If 6aa-2b drops the `PermissionRequest` entry and keeps only `Notification`, the Needs-you signal for a Claude permission prompt arrives **about six seconds late and not at all while the person is typing** (terminal sessions defer on each keystroke). A person who answers inside six seconds never produces it. That is acceptable for a banner, not for an instant row change.
- A **report-only `PermissionRequest` entry** (same bridge, an `event` subcommand, exit 0, empty stdout, short timeout) gives the immediate start. It is allowed to stay without holding anything. The `fold_event` arm for `PermissionRequest` already exists.
- The end of the wait is inferred from the next event. After a **denial** or an **interrupt** nothing arrives until the next `PreToolUse`, `Stop` (not after an interrupt) or `UserPromptSubmit`, or `idle_prompt` about a minute later. The row would stay Needs you until then. Installing `PostToolUseFailure` adds nothing for that gap (it skips denials). This is a gap in Claude Code's signals, not a bug in Marshell.
- A report-only hook installed on `PermissionRequest` must keep stdout empty. A non-JSON line on stdout of an exit-0 hook is plain text and harmless there, but a line starting `{` that fails the schema is a non-blocking error and prints a "hook failed" notice.

## Permission modes: when there is no prompt

Sources: [permission modes](https://code.claude.com/docs/en/permission-modes.md) (fetched 2026-12-06) and the hooks page's `permission_mode` field (`default`, `plan`, `acceptEdits`, `auto`, `dontAsk`, `bypassPermissions`; Manual arrives as `default`).

| Mode | Prompts? | Hook consequence |
|---|---|---|
| `default` | Yes for anything beyond reads in the working directories and other no-approval actions. | `PermissionRequest` and, after about six seconds, `permission_prompt` fire. |
| `acceptEdits` | Prompts for what edits and common filesystem commands don't cover (other commands, protected paths). | Same, for those calls. |
| `plan` | Reads allowed. Edits and commands prompt (or go to the classifier when auto mode is available). `ExitPlanMode` asks for the plan's approval. | `PermissionRequest` fires for the plan approval too: the hooks page says `AskUserQuestion` and `ExitPlanMode` "need" `updatedInput` in an allow, so they do reach this event. A report-only hook must not try to answer them. |
| `auto` | A classifier decides. A prompt appears again after 3 blocks in a row or 20 in total, and for the critical-path `rm` prompt (two-minute countdown, v2.1.281+). | `PermissionRequest` fires only for those prompts. `PermissionDenied` fires for each classifier denial. |
| `dontAsk` | Never: anything that would prompt is denied. | No prompt, so no wait. |
| `bypassPermissions` | No, except "actions no mode auto-approves": ask rules, `AskUserQuestion` and MCP tools marked `requiresUserInteraction`, critical-path `rm`, the first file transfer to a connector, the `isolatePeerMachines` cross-session approval, and reads or writes outside the working directories when the matching `permissions.block…OutsideWorkingDirectories` setting is on. A PreToolUse `deny` still blocks. | Those prompts do fire `PermissionRequest`. |

A session that says Needs you from `permission_mode: "bypassPermissions"` is therefore possible, and `AskUserQuestion` is such a case: Marshell's fold also reads `PreToolUse` for `AskUserQuestion`, which fires with no delay.

## When a hook fails, times out or its program is missing

Source: hooks reference sections "Exit code output", "Timeouts", "Block the action when a hook fails", "Failed hooks on Windows without Git Bash". Version gate for `onFailure`: **2.1.295** (changelog, entry in 2.1.295's block; docs line "Requires Claude Code v2.1.295 or later").

| Case | Documented result |
|---|---|
| Exit 0, empty stdout | Success, no decision. |
| Exit 2 | Blocks on `PreToolUse`, `UserPromptSubmit`, `Stop`, `SubagentStop`, `PostToolBatch`, `PreCompact`, `Elicitation` and a few more. **Does not block** on `PermissionRequest` ("Not read as a decision"), `Notification`, `PostToolUse`, `PostToolUseFailure`, `PermissionDenied`, `StopFailure`, `SessionStart`, `SessionEnd`, `SubagentStart`. |
| Any other non-zero exit, a program that fails to start (missing `.exe`), invalid JSON | "Non-blocking error. The action proceeds" unless `onFailure: "block"` is set. A `PreToolUse` failure shows a `<hook name> hook failed` notice in the transcript. |
| Timeout | Claude Code cancels the hook and discards its output. On `PreToolUse` it "doesn't block the tool call" ("don't count on a stalled hook to act as a gate"). `UserPromptSubmit` carries on without the context. `PreModelSwitch` is the one event where a timeout blocks. Default timeouts: 600 s command, 30 s on `UserPromptSubmit`, 10 s on `MessageDisplay`, `SessionEnd` shares a 1.5 s budget (raised to a longer per-hook `timeout`, up to 60 s). |
| `onFailure: "block"` | A failure or timeout does what exit 2 does on that event, except on `PermissionRequest`, where it **denies the request**. No effect on `Stop`, `SubagentStop`, `TaskCompleted`, `TeammateIdle` or background (`async`) hooks. |
| Windows without Git Bash | A **shell-form** `PreToolUse`, `PermissionRequest` or `PreSkillShellCommand` hook with `onFailure` unset can **block** on a failure ("only exit code 0 or 2 counts as this hook's verdict"; fixes in changelog 2.1.299, 2.1.309, 2.1.310). The docs' fix for one `.exe` is exec form (`command` plus `args`), and they say that without `onFailure: "block"` "the call can go ahead when the program fails, is missing, or times out". Marshell's entries are exec form, so the carry-on rule applies. **Not verified on this PC**: a run with a missing bridge was not done. |
| Fixed in 2.1.288 | `PreToolUse` and `PermissionRequest` hooks skipped because matching failed or the input could not be serialized now block the call. Not a bridge failure, but a case where a Marshell-owned `PermissionRequest` or `PreToolUse` entry could still end a call, unlike the other events. |

Per event, for Marshell's set, with no `onFailure`: `PreToolUse`, `PostToolUse`, `PermissionRequest`, `Notification`, `Stop`, `StopFailure`, `UserPromptSubmit`, `SessionStart`, `SessionEnd`, `SubagentStart`, `SubagentStop` all carry on when the bridge fails, times out or is missing. Exit 2 is the only code that can change anything, and a bridge that exits 0 or 1 never does.

## Left unknown

- Whether the terminal dialog appears **before** a `PermissionRequest` hook returns or only after (the page says hooks "run alongside your host" only for SDK or `--permission-prompt-tool`). A report-only hook with a 5 s `timeout` could hold the dialog for up to that long if the dialog waits. Needs a live run with a scratch config folder.
- The exact `PermissionRequest` exit-0 sentence is a general rule, not repeated on that event's own section.
- Whether Esc at the prompt fires any hook (docs say `Stop` does not run on a user interrupt; `PostToolUseFailure` is not fired for a denial).
- Whether `permission_prompt` fires again for a second prompt that waits behind an open dialog: the docs say it is timed from when the request arrives, so it can fire while the request still waits.
- The other four agent CLIs are out of this note.
