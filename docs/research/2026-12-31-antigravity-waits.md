# Antigravity CLI 1.6.6: what reports each wait on the person (#785)

- Date: 2026-12-31. Question: for each way `agy` can wait on the person, which hook event, status-line field or other official signal reports it, with which fields, and what ends it. Also: the status line's fields and states, the hook events, what reports Esc, and whether anything runs before the first-run screens.
- PC: `agy --version` printed `1.6.6`; `agy --help` was the only other run. No session, app or build was started, and `~/.gemini` was not touched.
- Marks: **[D]** documented (URL), **[B]** read in the installed program (`agy.exe` strings), **[N]** seen in an earlier note (with its `agy` version), **[S]** read in a dependency's source.

## Answer

1. **Hooks have no wait event.** There are six (`SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`). None is a notification or permission event [D].
2. **The status line reports one wait:** `tool_confirmation_pending` (a tool approval). No other field is documented as a wait [D].
3. **agy does write its waits into the terminal stream**, in two official forms StackADE can read, both since before 1.6.4:
   - **OSC 9;4 state 4 (warning)** = "Needs input": "tool approval, a clarifying question, sign-in, workspace trust, or plan review" [D]. It does not say which.
   - **OSC 7501** (program status, since 1.4.0): "working, waiting for your input, done, or failed" [D, changelog]. The protocol's waiting state is `state=blocked` with `kind=permission|question|auth` [D, spec]. Which `kind` agy sends for which screen was not found.
4. **agy sends neither to StackADE today** (inferred). 9;4 is auto-detected only for Ghostty, iTerm2, Windows Terminal and ConEmu [D], and StackADE removes `WT_SESSION` from its sessions (`crates/core/src/pty/session.rs`, `HOST_TERMINAL_MARKERS`). 7501 is sent after a support query the terminal must answer [D], and nothing in StackADE parses or answers 7501. **Both can be forced per session: `AGY_CLI_OSC94=on`, `AGY_CLI_OSC7501=on`** [D].

## The waits

| Wait | Signal | Told apart by | End | Evidence |
| --- | --- | --- | --- | --- |
| Permission | status line `tool_confirmation_pending: true` (also a subagent's); OSC 9;4;4; OSC 7501 blocked | only the status-line key is particular to it | status line without the key; 9;4 cleared; next 7501 report. Hooks: `PostToolUse` after an allow | [D] statusline; [N] 1.4.7, 1.6.4 |
| Its own question | hook `PreToolUse` with `toolCall.name == "ask_question"`, `args.questions[]`; OSC 9;4;4; 7501 blocked | the tool name (hook) | expected `PostToolUse` of the same `stepIdx`; 9;4 cleared | [D] hooks tool list; no body recorded. Whether `tool_confirmation_pending` is also set: unknown |
| Plan or artifact review | OSC 9;4;4; 7501 blocked. Status line `agent_state: "reviewing"` exists, meaning not documented. Hook: the artifact write's `ArtifactMetadata.request_feedback = true` | maybe `reviewing`; maybe the write's arguments | unknown: approval or rejection is submitted on leaving the review panel (Esc) and starts the next turn | [D] statusline, artifacts; [B] "Set request_feedback = true in ArtifactMetadata for user review" |
| Folder trust | OSC 9;4;4 | nothing: same as every wait | 9;4 cleared | [D] statusline. No hook or status-line field found |
| First run: colours, terms, data-use box | **none found** | | | 9;4's list does not name onboarding [D]; the row read "Idle" [N] 1.6.4 |
| Sign-in missing | OSC 9;4;4 (failure: 9;4 error); 7501 `blocked`, "Sign in required". Status line `agent_state: "authenticating"` exists, but also shows during a silent sign-in | likely `kind=auth` (unverified) | `working` / cleared | [D] statusline; [D] changelog 1.6.5: agy used to flash `blocked` "Sign in required" while checking saved credentials |
| Sign-in expired mid-session | **not found** separately; presumably as above, or a turn error | | | searched changelog, statusline and reference pages |
| MCP sign-in (OAuth) | 7501 `blocked` | unknown kind | next report | [D] changelog ("not reporting `blocked` during MCP OAuth sign-in" fixed) |
| MCP elicitation | hooks see only the tool (`call_mcp_tool` with `ServerName`, `ToolName`, or `mcp_<server>_<tool>`); nothing names an elicitation | none | | [D] hooks. Whether 9;4 or 7501 covers it: not documented |

## Terminal signals

| Signal | When | Setting | Notes |
| --- | --- | --- | --- |
| OSC 7501 | working, waiting, done, error, idle | on where the query is answered; `AGY_CLI_OSC7501=on/off`; `AGY_CLI_OSC7501_MESSAGES=brief` drops the message ("the pending command or question") | `title` (conversation title) is sent on every state [D]: personal text, keep none of it. [B] holds `]7501;?` (query) and `]7501;` |
| OSC 9;4 | warning = needs input; error; indeterminate = voice; hidden when idle, working, done, cancelled | auto for four terminals; `AGY_CLI_OSC94=on/off` | [D] |
| Bell and desktop notification (OSC 9) | needs approval or an answer, or turn finished | `notifications`, default `false` | also fires on "finished", so it does not tell a wait. 1.6.6 stops it for auto-approved subagent steps, panels, cancel. [D] |
| Window title | status icon and Agent View's waiting count | `terminalTitle` (`off` by default), `title` script, `/title` | the person's own settings. A `title` script gets the status line's JSON, so no new field. [D] |
| OSC 777 | not found | | searched changelog and statusline, title, reference pages |

- **ConPTY passes both through.** The pinned ConPTY 1.25 writes the program's VT string to the pipe as it came (`WriteCharsVT`, `src/host/_stream.cpp`), unknown OSC included [S] https://github.com/microsoft/terminal/blob/v1.25.923.0/src/host/_stream.cpp. Not measured with agy. Windows' own ConPTY was not checked.
- **What StackADE does with them now:** `pty/osc133.rs` already reads 9;4 (`Mark::Progress`), but `registry.rs` uses it only to hold "Working" on a row without hook status; 4 releases the hold. agy rows have hook status. No code reads 7501.
- **No screen reading is needed** for either: both are the harness's own report.
- `--settings` takes session-only settings JSON (`--help`), a way to set `notifications` without writing the person's file. Not tried.

## Status line

Fields [D] https://antigravity.google/docs/cli/statusline: `cwd`, `session_id`, `conversation_id`, `conversation_title`, `transcript_path`, `model` (`id`, `display_name`, `effort`; 1.6.5 added `quota_bucket`), `workspace`, `version`, `context_window`, `exceeds_200k_tokens`, `agent`, `product`, `quota`, `agent_state`, `vcs`, `cycle_mode`, `sandbox`, `subagents`, `artifact_count`, `plan_tier`, `email`, `pending_input_count`, `tool_confirmation_pending`, `task_count`, `terminal_width`, `vim`, `cost`.

`agent_state`: `idle`, `working`, `tool_use`, `reviewing`, `authenticating`, `initializing`, `error`. It runs on a state change, at most every 300 ms.

StackADE reads the id, `model`, `context_window.used_percentage` and `tool_confirmation_pending`. Unused and possibly about a wait: `agent_state` (`reviewing`, `authenticating`, `error`), `subagents[].status == "waiting"` (1.5.28; the top-level key is already true then), `artifact_count` (a count of artifacts, not of pending reviews).

## Hooks

The six events above [D] https://antigravity.google/docs/hooks. Common fields include `conversationId`, `rootConversationId`, `hookEventName`, `cwd`, `transcriptPath`. `PreToolUse` and `PostToolUse` add `toolCall {id, name, args}`, `stepIdx`; `Stop` adds `terminationReason`, `error`, `fullyIdle`, `continuationActive`. StackADE uses all six (`PreToolUse` as the approve entry), so no unused event exists. It does not use the `ask_question` tool name: `tool_phrase` reads it as plain "Working".

## Changes since 1.6.4 (1.6.5 of 2026-12-29, 1.6.6 of 2026-12-30)

[D] https://github.com/google-antigravity/antigravity-cli/blob/main/CHANGELOG.md. No new hook event or wait field.

- 1.6.5: `model.quota_bucket`; no more false `blocked` "Sign in required" (7501, 9;4, title) at startup; a hook deny with no reason now says which hook; `Ctrl+K` can no longer approve a hidden request; `Esc` on a tool approval now cancels the turn in cases where it only denied the tool.
- 1.6.6: notifications wait for background work, fire for prompts behind an open panel and for subagent approvals, and no longer fire on cancel.

## Esc (interrupt)

- **Hook:** `Stop` with `terminationReason: "USER_CANCELED"` is documented [D] hooks; [B] lists the same. **Never recorded**: both `Stop` fixtures are `NO_TOOL_CALL`. StackADE reads any `Stop` without `error` as Done.
- **Terminal:** 9;4 shows no bar for a cancelled turn [D]. What 7501 sends on cancel is not documented (1.6.5 changelog: its `done` preview keeps a canceled response visible).
- Key: Esc "halts active streams"; Ctrl+C interrupts the turn [D] https://antigravity.google/docs/cli/reference. File-edit approvals ignore Esc [D, changelog 1.6.5].

## Before the first-run screens, trust and sign-in

- **Status line:** runs while `agent_state` is `authenticating`, with an empty `conversation_id` and `model: null` [N] (fixture `statusline/1.6.4/authenticating.json`, a signed-in home). Whether it runs on the sign-in menu, the trust question or the colour and terms screens: **not found**.
- **Hooks:** they belong to a conversation's model calls, so none can fire before the first prompt [D]. The hand test of 2026-12-31 did not get past the terms screen. Workspace hooks are blocked in an untrusted folder; user-global ones (StackADE's) are not [D] https://antigravity.google/docs/workspace-trust (written for the desktop app).
- **Terminal signals:** 9;4 covers sign-in and trust [D]; 7501 reports sign-in before it is done [D, changelog]. Neither is documented for onboarding.

## What this changes in earlier notes

- `2026-12-06-antigravity-wait-signals.md` ("the flag is the whole signal for agy"): no longer true, see OSC 9;4 and 7501.
- `2026-10-26-antigravity-hooks.md` (a failing `PreToolUse` or `{}` blocks the tool): since 1.5.25 user and workspace `PreToolUse` hooks **fail open**, and since 1.5.30 `{}` means `allow` with normal permission checks [D, changelog; hooks page]. Since 1.5.8 hook commands reach `cmd.exe` exactly as written, so the quoting finding (A2) is also out of date.

## Needs a probe

Setup: a scratch home by `live-check.ps1 start -Scratch <dir> -AgyAuth`, with `AGY_CLI_OSC94=on` and `AGY_CLI_OSC7501=on` in the environment the app starts with. In the webview over CDP, register `term.parser.registerOscHandler(9, ...)` and `(7501, ...)` on the tab's xterm, each logging the time and data and returning false. Record hook bodies and status lines as `2026-12-26-codex-antigravity-hook-events.md` did. Store no `title` or `msg` text unscrubbed.

1. **Permission:** default mode, ask for `echo hi`; answer yes. Repeat with no, and with Esc.
2. **Question:** "Ask me one multiple-choice question with your ask_question tool." Note `PreToolUse`, `agent_state`, `tool_confirmation_pending`, 7501 `kind`; answer. Repeat and press Esc.
3. **Plan:** `/plan add a hello file`. At the review note `agent_state`, `artifact_count`, the write's `args`; approve. Repeat with reject. Repeat with a `/plan` typed mid-session.
4. **Esc mid-answer:** a long reply, Esc. Is there a `Stop`, its `terminationReason`, and what 9;4 and 7501 send. Then Esc during a `run_command`.
5. **Trust:** start in a folder never trusted. Note what arrives before answering; then answer.
6. **Sign-in:** a second scratch home without `-AgyAuth`. Watch the colour, terms and login screens; do not finish the sign-in. Accepting the terms is the owner's call. An expired sign-in can't be provoked without touching a credential file.
7. **MCP:** a local test server that sends an elicitation; note hooks and terminal signals.
8. **Query without forcing:** unset `AGY_CLI_OSC7501` and log whether `OSC 7501 ; ?` reaches xterm, and whether a reply sent back gets reports (ConPTY may answer agy's device-attributes probe first).

## Sources

- https://antigravity.google/docs/cli/statusline , /docs/hooks , /docs/cli/reference , /docs/cli/artifacts , /docs/implementation-plan , /docs/plan , /docs/cli/agent-view , /docs/cli/commands/title , /docs/workspace-trust (the `.md` form of each, read 2026-12-31)
- https://github.com/google-antigravity/antigravity-cli/blob/main/CHANGELOG.md
- https://www.superlogical.com/rex/docs/build/program-status (OSC 7501, revision 0.4)
- Agent View (`agy agentview --needs-you`) lists waits, but only for conversations on agy's shared server; a plain `agy` tab is not in its "Needs you" [D] agent-view. No machine-readable output of it was found.
