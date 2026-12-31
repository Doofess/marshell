# Claude Code: which official signal reports each wait on the person

- **Date:** 2026-12-31. **For:** #785, #695. **Branch:** `research-claude-waits`, from `needs-you-762-785`.
- **Versions:** this PC has Claude Code 2.1.358 (`claude --version`).
- **Not done:** no session, app or build was started. Nothing new was observed live.

## How to read the evidence

| Mark | Meaning |
| --- | --- |
| **D** | Documented, fetched 2026-12-31: [hooks](https://code.claude.com/docs/en/hooks.md), [permission modes](https://code.claude.com/docs/en/permission-modes.md), [permissions](https://code.claude.com/docs/en/permissions.md), [settings](https://code.claude.com/docs/en/settings.md), [errors](https://code.claude.com/docs/en/errors.md), [MCP](https://code.claude.com/docs/en/mcp.md), [interactive mode](https://code.claude.com/docs/en/interactive-mode.md), [changelog](https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md) |
| **P** | Read in the installed `claude.exe` 2.1.358 (strings only; the code is mostly compiled) |
| **N** | Seen in an earlier run on this PC: the live check of 2026-12-31 (`77b5ece7`), #695, and that check's `hooks.log` (scratch home `lc-1228-1`, 2026-12-28 and 2026-12-31, 2.1.358, logging hooks on 14 events with no matcher) |

## Answer

1. A permission, a question and a Plan-mode plan approval are reported at once by `PermissionRequest`, told apart by `tool_name`. StackADE already installs it.
2. `Interrupt` (2.1.335) reports the end of a wait closed by Esc or No, including at a plan approval. StackADE does not install it for Claude Code.
3. The `/plan` side panel, folder trust and `.mcp.json` approval have **no documented signal** for the wait. A missing sign-in has none before a prompt is sent.
4. No event says "approved". The first sign after a yes is `PostToolUse` or `PostToolUseFailure`, when the tool ends.

## 1. The waits

| Wait | Start signal and fields | When | End signal | Evidence |
| --- | --- | --- | --- | --- |
| Tool permission | `PermissionRequest`: `tool_name`, `tool_input`, optional `permission_suggestions`, `permission_mode`; `agent_id` when a subagent asks; no `tool_use_id`. Matcher: tool name | at once | yes: `PostToolUse` / `PostToolUseFailure` after the tool ran. No or Esc: `Interrupt` (`reason: permission_denied`) | D, N |
| same, late | `Notification` `permission_prompt`, `message` "Claude needs your permission" | about 6 s, deferred by each keystroke | none of its own | D, N |
| Sandboxed command's network request | **only** `Notification` `permission_prompt` (no `PermissionRequest`); 2.1.246+ in a terminal | about 6 s | none of its own | D |
| `AskUserQuestion` | `PreToolUse`, then `PermissionRequest` about 110 ms later, both `tool_name: AskUserQuestion`; `tool_input.questions` | at once | answered: `PostToolUse`. Esc: `Interrupt` expected, not seen | D, N |
| Plan approval (Plan mode) | `PreToolUse`, `PermissionRequest`, `tool_name: ExitPlanMode`, `tool_input.plan`, `planFilePath`; then `permission_prompt` with `message` "Claude Code needs your approval for the plan" | at once; notification about 6 s | approve: `PostToolUse`. Esc: `Interrupt` (seen) | D, N |
| Plan in the `/plan` side panel | **none**. No `ExitPlanMode`. The turn ends with `Stop`; about 60 s later `idle_prompt` "Claude is waiting for your input", the same as any idle turn | - | pressing Enter: not logged; probe 1 | D, N, P |
| Folder to trust | **none**: all settings-file hooks and the status line are held back until the folder is trusted | - | `SessionStart` after accepting (timing: probe 3) | D, N |
| Hooks to approve | Claude Code has no separate dialog: the trust dialog covers hooks (`/hooks` is read-only) | - | as trust | D |
| `.mcp.json` server to approve | **no event or notification type documented** | at startup | none | D; probe 3 |
| MCP elicitation | `Elicitation`: `mcp_server_name`, `message`, `mode` (`form`/`url`), `url`, `elicitation_id`, `requested_schema`. Matcher: server name. Exit 0 with no output leaves the dialog to the person | at once (2.1.76+) | `ElicitationResult` (`action`: `accept`, `decline`, `cancel`); URL mode also `elicitation_complete` | D |
| same, late | `Notification` `elicitation_dialog` / `elicitation_url_dialog` | about 6 s | `elicitation_response` | D |
| Expired or revoked sign-in | `StopFailure`, `error: authentication_failed` (also `oauth_org_not_allowed`) | only when a request fails, so after a prompt | `auth_success` (or `auth_storage_failure`, 2.1.288+) after `/login` | D |
| Missing sign-in at startup | **none documented** for the sign-in screen | - | - | N (no hooks in that run); probe 4 |

### Plan, `/plan` and the side panel

- D: from 2.1.346 `/plan` can open the plan in a sidebar, only in fullscreen mode in a terminal at least 110 columns wide. The session stays in its permission mode and "Claude carries out the plan without calling `ExitPlanMode`".
- D: `--permission-mode plan` uses plan mode instead, with `ExitPlanMode`. So does disabling the `cc-plugin-plan` mod.
- D: **"If a hook in a settings file or a plugin's `hooks/hooks.json` names that tool in its matcher when the session starts, `/plan` enters plan mode instead."** So a hook entry with matcher `ExitPlanMode` would turn the panel off and bring back `PermissionRequest`. It changes what the person's `/plan` does, so it is a decision, not only an adapter change.
- P: the program holds "Plans open in a sidebar here, without plan mode.", "[ Start ]" and "Turn this off to use plan mode instead".
- N (inferred from the order of events, the log holds no prompt): the `/plan` attempt of 00:34 gave `UserPromptSubmit`, `PreToolUse` Write, `PostToolUse`, `Stop`, `idle_prompt`. No `plugin_notification`, although `Notification` was hooked for all types.

### Trust and sign-in

- D: "Claude Code holds back hooks from every settings file, including your own `~/.claude/settings.json`, until you accept the workspace trust dialog for the folder". Managed-settings hooks were not checked.
- D: trust is stored as `projects["<path>"].hasTrustDialogAccepted` in `~/.claude.json`. It tells beforehand that a dialog is likely, not that one is up. In the home directory trust is not stored.
- D: `claude auth status --json` reports sign-in outside a session (`loginExpiresAt` from 2.1.318). `claude mcp list` shows `Pending approval` for an unapproved `.mcp.json` server. Neither was run here.

### Other waits found on the way

| Wait | Signal | End |
| --- | --- | --- |
| Usage limit reset while the PC slept over 30 min: waits for Enter | `quota_auto_resume_stale` (2.1.234+) | next `UserPromptSubmit` or `PreToolUse`: not verified |
| Agent team teammate setup question, auto mode's billing notice, background session waiting (agent view) | `agent_needs_input`, about 6 s | `agent_completed` for a background session only |
| Critical-path `rm` and other prompts in auto or bypass mode | `PermissionRequest` | as a permission |

P: "An MCP server needs your input", "Claude Code needs your input", "Claude Code wants to enter plan mode" and a `worker_permission_prompt` name are in the program. Which types carry them was not established.

## 2. Events and notification types StackADE does not use

Installed (`crates/core/src/agents/claude/hooks.rs`): `SessionStart`, `UserPromptSubmit`, `PreToolUse`, `PostToolUse`, `Notification`, `Stop`, `StopFailure`, `SubagentStart`, `SubagentStop`, `SessionEnd`, `PermissionRequest`.

The 34 events (D): `SessionStart`, `Setup`, `UserPromptSubmit`, `UserPromptExpansion`, `PreSkillShellCommand`, `PreToolUse`, `PermissionRequest`, `PermissionDenied`, `PostToolUse`, `PostToolUseFailure`, `PostToolBatch`, `Notification`, `MessageDisplay`, `SubagentStart`, `SubagentStop`, `TaskCreated`, `TaskCompleted`, `Stop`, `StopFailure`, `Interrupt`, `TeammateIdle`, `InstructionsLoaded`, `ConfigChange`, `CwdChanged`, `DirectoryAdded`, `FileChanged`, `WorktreeCreate`, `WorktreeRemove`, `PreCompact`, `PostCompact`, `PreModelSwitch`, `PostModelSwitch`, `Elicitation`, `ElicitationResult`, `SessionEnd`.

Not installed and useful:

| Event | Gives |
| --- | --- |
| `Interrupt` | the end of a wait or turn stopped by Esc or No |
| `PostToolUseFailure` | the end of an approved call that failed. Without it the row has no end signal there until the next event. Not fired for a denial or a cancelled running tool |
| `Elicitation`, `ElicitationResult` | start and end of an MCP question, at once |
| `PostToolBatch` | the end of a batch. `status.rs` already folds it, but `STATUS_EVENTS` does not install it |
| `PermissionDenied` | auto mode's denials only; no person waits |

The 14 notification types (D): `permission_prompt`, `idle_prompt`, `auth_success`, `auth_storage_failure`, `elicitation_dialog`, `elicitation_url_dialog`, `elicitation_complete`, `elicitation_response`, `agent_needs_input`, `agent_completed`, `quota_auto_resume_fired`, `quota_auto_resume_stale`, `quota_auto_resume_disabled`, `plugin_notification`.

`fold_event` acts on `permission_prompt` and `idle_prompt` only. StackADE's `Notification` entry has no matcher, so the others already reach the core: using them needs no new hook entry. Wait-related: `elicitation_*`, `agent_needs_input`, `quota_auto_resume_stale`.

## 3. `Interrupt`

- **Since:** 2.1.335 (D: hooks page and changelog).
- **Fields:** common fields, `source` (`user`, `session`, `system`; also the matcher), `reason` (`stop`, `permission_denied`, `rewind`, `other`), optional `via` (`terminal`, `client`). No `agent_id` is documented, and none was in the five logged (N; their `reason`/`source`/`via` values were not logged).
- **Also (D):** output and exit code ignored; `async` ignored; not run while Claude Code exits, or when queued messages sent with `Ctrl+Enter` interrupt the turn. Scope: the main conversation's turn.

| Esc ... | Fires? | Evidence |
| --- | --- | --- |
| during a reply | yes, `stop` | D, N (00:25:28) |
| during a tool call | yes by the docs ("while Claude works") | D; not seen |
| before any reply | not stated. Esc while `UserPromptSubmit` hooks still run returns the text to the input | probe 2 |
| inside a subagent | not stated; a foreground subagent is part of the main turn, a background one after the main `Stop` is not | probe 2 |
| at a permission prompt | yes, `permission_denied`; a No too | D, N (01:07:40, 01:10:27, one Esc and one No) |
| at a plan approval | yes | N (00:38:01, after `ExitPlanMode`'s `PermissionRequest`) |

This answers #695's "Esc at a plan approval leaves the row on Working": the hook was sent, and StackADE did not install it.

### An older Claude Code and an unknown hook event name

- D (changelog 2.1.101): "an unrecognized hook event name in `settings.json` no longer causes the entire file to be ignored". So **before 2.1.101 the whole file was ignored**.
- D: now it is a Settings Warning: the entry is skipped and the rest stays. The hooks page says an earlier version, such as 2.1.331, "opens each interactive terminal session with a warning dialog: `Unknown hook event "PreSkillShellCommand" was ignored`".
- So writing `Interrupt` for a Claude Code older than 2.1.335 should give a warning dialog at every start (inferred from that example). `mod.rs` accepts versions from 2.1.302, so **install `Interrupt` only from 2.1.335**. A downgrade after the install would show the same dialog.

## 4. Do hooks run before trust or sign-in?

- **Before trust: no** (D, quoted above), in an interactive session. `-p` and SDK runs count as trusted. N agrees: no hook at the trust question.
- **Before sign-in: not documented.** Searched the hooks page for "sign-in", "login", "signed out". The live check's signed-out run had no hooks installed, so it shows nothing. Probe 4.

## Changes to earlier notes

- `2026-12-06-claude-code-wait-signals.md` (on `origin/research-wait-signals-claude`) says a denial and an interrupt fire no hook. From 2.1.335 `Interrupt` covers both. Its event review missed `Interrupt`.
- The live check's "a plan after `/plan`: not noticed" stands, and is by Claude Code's design.
- Seen in the log (N): a background subagent's `PermissionRequest` came **after** the main `Stop`, with `agent_id`. `SubagentStop` events with an empty `agent_type` also appear with no `SubagentStart`.

## Recorded bodies (#797)

`crates/core/tests/fixtures/claude/2.1.358/` holds the hook events of a plan to approve and of a question, from the hook logger of the probe on 2026-12-31. The logger kept no whole bodies: it wrote each event's list of keys, the event, tool, mode, message and tool-use id, and the first 160 characters of `tool_input` (200 of `tool_response`).

- As recorded: the keys, those values, both questions' input (its cut end is in the result), a plan's `PostToolUse` with an empty `tool_input` and the mode `auto`, and the two notification messages.
- Stand-ins: the session, prompt and scratch folder ids, every path, `effort`, and the end of the plan's text. A plan's input may hold more fields after the cut.
- Left out, since only their names are known: `context_window` and `model`, and `duration_ms` of the result.

## The side panel, probed (#798)

Claude Code 2.1.358 with Sonnet 5.6 in a scratch config folder on 2026-12-31, with a hook logger that kept whole bodies, the terminal's output beside it. This answers probe 1 below.

- **The plan's file** is `<config folder>\plans\<session id>-drafts\plan-for-review.md`, written with `Write` and changed with `Edit`. The same event's `transcript_path` is `<config folder>\projects\<project>\<session id>.jsonl`. Regular plan mode writes `plans\<words>-of-<session id>.md`.
- **A turn** has one `prompt_id` in all its events, new with each `UserPromptSubmit`. A line run with `!` ends with a `Stop` that has a new one and no `UserPromptSubmit`. `SessionEnd` has one of its own, and `SessionStart` none.
- **The turn's end:** `PostToolUse`, about 1.3 s later `Stop`, and 30 ms after that the report `done`. Esc between the two gives the report `idle` after 80 ms and no `Stop`; Esc 50 ms before the `Stop` gave both, the hook first. The panel stayed open with "[ Start ]" in each.
- **Starting it** sends "Start the plan" as a message, and a comment sends one that begins "On the plan:". Esc in the prompt box and a click on ✕ close the panel with no event; → and `/plan open` open it again, with none either.
- **The keyboard** stays in the prompt box at the left while the panel is open. The panel's foot says "enter to start · → to comment · esc to close": Enter on an empty box starts the plan, typed text goes into the box and Enter then sends that text, and after → typed text is a comment. Esc in the comment view goes back and leaves the panel open.
- **Not told apart:** a command's result doesn't say whether it wrote a file. After a plan was carried out by commands alone, or in the turn that wrote it, Claude Code's own panel still offered "[ Start ]".
- **Not tried:** a subagent that writes the plan or another file, a compaction with the panel open, and a config folder in WSL.

### Recorded bodies (#798)

The files of `crates/core/tests/fixtures/claude/2.1.358/` with `-panel` in their name, and `PostToolUse-plan-mode-file.json`, are whole bodies of that log.

- As recorded: every key and its order, the event, tool, notification type and message, `reason`, `source`, `type`, `permission_mode` but the one named below, `effort`, `model`, `context_window`, `duration_ms` and the flags.
- Stand-ins:
  - every id: the session `…0001` (`…0005` after `/clear`), the turn's `prompt_id` `…0002` (`…0003` for the line run with `!` and for `SessionEnd`), `tool_use_id` `toolu_` and a number, and the subagent's `a0000000000000001`. The change of a comment and the ticks were turns of their own, and have the first turn's `prompt_id` here;
  - every path: the config folder `C:\Users\user\.claude`, the project `C:\work\proj` and its folder name, the scratch folder, the written file `a.txt` and plan mode's `stand-in-name`;
  - every text: the prompt, the plan and its changes with the line numbers of their patch, the other file's content, the last answer, the command's folder and its output;
  - the subagent's `permission_mode`, whose recorded one was from a session in plan mode.
- Checked with `cargo test -p stackade-core --test fixtures_scrubbed` (ids, addresses and the user's folder), and by a search of the new files for the log's own ids, user name, folder names, plan words and tool-use ids, which found none.

## Needs a probe

Common setup, when no other live check is timing: scratch `CLAUDE_CONFIG_DIR` (the signed-in `lc-1228-1/cc` serves 1 to 3), a hook logger on all 34 events with no matcher that writes a timestamp and the **whole input**, a fresh scratch folder, and `claude` started by hand in a terminal at least 110 columns wide.

1. **`/plan` panel.** Trust the folder. Type `/plan write a.txt`. Wait 90 s at "[ Start ]". Press Enter. Record every event and whether Enter gives `UserPromptSubmit`. Repeat: press Esc instead. Repeat with a `PreToolUse` entry matched `ExitPlanMode` added before the start, and confirm plan mode and `PermissionRequest` come back.
2. **Esc.** (a) Send a prompt and press Esc within 1 s, before text appears. (b) Allow `sleep 60`, press Esc while it runs. (c) Ask for a foreground subagent that runs `sleep 60`, press Esc. (d) The same in the background, Esc after the main `Stop`. (e) Esc at an `AskUserQuestion`. (f) At a permission prompt, answer No with typed feedback. Record `Interrupt`, `reason`, `source`, `via`, `agent_id`.
3. **Trust and `.mcp.json`.** Put a harmless stdio server in the folder's `.mcp.json`. Start, wait 30 s at trust, accept, wait 30 s at the server approval, approve. Note whether `SessionStart` or any `Notification` comes before the approval is answered.
4. **Sign-in.** With an empty new config folder holding only the logger's `settings.json`: start, wait at each first-run screen, stop before signing in. Then the same after onboarding with `claude auth logout` in that scratch folder only (never the owner's): send a prompt and record `StopFailure`.
5. **Elicitation.** A scratch MCP server that elicits a form: check the order of `Elicitation`, `elicitation_dialog`, `ElicitationResult`, and whether Esc sends `ElicitationResult` with `cancel`.
