# Antigravity (agy): which signal says the session waits on the person, and which says the wait ended

- Date: 2026-12-06. For slice 6aa-2b (issue #238, `docs/PLAN.md` §9 decision 20): Marshell stops holding and answering permission requests, and needs a report-only signal.
- agy on this PC: `agy --version` printed `1.5.25`. `agy --help` was the only probe run. No live run was made on 1.5.25, so everything marked "1.4.7" was measured earlier and has not been re-checked on 1.5.25.
- Sources: the repo's notes (`2026-10-26-antigravity-hooks.md`, `2026-10-26-antigravity-adapter-live-check.md`, `2026-10-31-antigravity-context-spike.md`, `antigravity-notes/`), the official pages https://antigravity.google/docs/hooks.md, /docs/permissions, /docs/settings, /docs/cli/statusline and /docs/cli/reference (read 2026-12-06, summarised by the fetch tool, so not verbatim), and Marshell's `crates/core/src/agents/antigravity/`. The real `~/.gemini` was not touched.

## Answer

1. **No hook event reports the prompt.** The documented events are `SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation` and `Stop`. None is a notification or permission-prompt event. The hooks page: "No separate notification event is documented."
2. **The signal that the wait starts is the status line's `tool_confirmation_pending: true`.** The docs say it is "True when a tool confirmation dialog is showing (omitted otherwise)". On 1.4.7 it turned true about 0.8 s after the `PreToolUse` that raised the prompt, and Marshell already reads it (`status.rs`, `confirmation_pending`).
3. **The wait ends when the status line runs again without that key** (the person answered). Hooks give supporting evidence: `PostToolUse` after an allowed call, and a next `PreToolUse`, `PreInvocation` or `Stop` after a refusal. No `PostToolUse` fires after a call a hook denied (1.4.7).
4. **`PreToolUse` can stay report-only.** Empty stdout and exit 0 leaves agy's own prompt untouched (1.4.7). `{}` is a deny, and any failure of the hook blocks the tool (1.4.7).
5. **No prompt, no signal:** under `--dangerously-skip-permissions` (and `toolPermission: always-proceed`) agy never asks. `PreToolUse` still fires, and `tool_confirmation_pending` is never set.

## 1. Candidate events

All hook bodies are camelCase JSON on stdin and carry `conversationId`, `workspacePaths`, `transcriptPath`, `artifactDirectoryPath`, `modelName`, `lastUserInput`. The docs (documented, 2026-12-06) add `hookEventName` and `cwd`. On 1.4.7 no body named its event and `workspacePaths` was `[]`, so the bridge's `--event` was needed; whether 1.5.25 sends `hookEventName` is not verified.

| Candidate | Payload, beyond the common fields | Fires when the prompt appears? | Report-only possible? | Wait's end |
| --- | --- | --- | --- | --- |
| `PreToolUse` | `toolCall {id, name, args}`, `stepIdx` | It fires before every tool in every mode tried, before the prompt (1.4.7). It also fires for calls that never prompt (a `read_file` in the workspace), so it cannot say that a prompt shows. | Yes: zero bytes and exit 0 leaves agy's prompt (1.4.7, A3). The docs add decisions `auto_approve` and `deny_unless_prior_grant`, `overwrite` and `permissionOverrides`; those are not report-only and were not tried. | The hook returns before the prompt shows, so it says nothing about the end. |
| `PostToolUse` | `toolCall`, `stepIdx`, `error` | No. It fires after the tool ran. | Output is `{}`. | It is the end of an approved wait. It does not fire after a hook deny (1.4.7). For a person's own refusal in agy's prompt: not verified. |
| `PreInvocation` / `PostInvocation` | `invocationNum`, `initialNumSteps` | No. They bracket model calls. | Yes (a failing one is logged and the turn goes on, 1.4.7). | A new `PreInvocation` after a tool step shows the loop moved on. |
| `Stop` | `executionNum`, `terminationReason` (`NO_TOOL_CALL`, `MAX_INVOCATIONS`, `ERROR`, `USER_CANCELED`), `error`, `fullyIdle`, `continuationActive` | No. | Yes, but `decision: continue` keeps the loop going. | Ends everything, including a wait cut off by Esc (`USER_CANCELED`, documented, not seen). |
| `SessionStart` | common only | No. | Yes. | None. |
| Status line command | stdin keys include `agent_state` (`idle`, `working`, `tool_use`, `reviewing`, `authenticating`, `initializing`, `error`) and `tool_confirmation_pending` | Yes: the only machine-readable flag, ~0.8 s after `PreToolUse` (1.4.7 live check, finding 1). | It only reports; it is no decision point. | The next run omits the key. It runs "whenever the agent state changes", at most every 300 ms, a run over 5 s is stopped, and 30 consecutive failures stop it for the session (documented). On 1.4.7 it ran only on changes: 50 s with no run while a prompt waited, so the flag stays up until the person answers. |
| `notifications` setting | none | A terminal bell and a desktop notification "when the agent needs your approval or an answer", also when a turn finishes (documented, default off). | Not a hook, and the setting is the person's. Whether the bell shows in the pty stream was not checked. | None. |

Which `agent_state` shows while a prompt waits was not recorded (during a hook's hold it said `working`). Do not infer a wait from `agent_state`.

Where this changes the repo's notes: `antigravity-notes/03-hook-bridge-protocol.md` has the bridge answering `allow` and `deny` on `PreToolUse`; the 2026-10-26 spike already showed that `allow` never skips agy's prompt and that the prompt is left alone only by an empty answer. That note's `terminationReason` example (`model_stop`) is not what agy sends (`NO_TOOL_CALL`).

## 2. When there is no prompt

- `--dangerously-skip-permissions`: "Auto-approve all tool permission requests without prompting" (`agy --help`, 1.5.25). The docs tie it to `always-proceed`, which takes precedence over `auto`. `PreToolUse` still fires, and a `deny` still blocks. `ask` and `force_ask` are both skipped (1.4.7).
- `--mode` takes `accept-edits`, `auto`, `plan` (`agy --help`, 1.5.25). Documented: `auto` approves workspace edits and sandboxed commands, and risky ones that leave the sandbox still ask; it is the starting mode from 1.5.7 where available. `accept-edits` approves workspace edits, and shell commands follow `toolPermission`. `default` asks for diff review. On 1.4.7, `accept-edits` ran `write_file` with no prompt, and in `auto` an `echo` still prompted.
- `toolPermission`: `request-review` (default), `proceed-in-sandbox`, `always-proceed`, `strict`. The pages don't say how `strict` differs.
- `permissions` allow/ask/deny rules in settings: deny beats ask beats allow (documented). A saved "always allow" rule skips the prompt for that command (1.4.7). Reads in the workspace never prompt.
- `dangerouslySkipPermissions: true` in `settings.json` did nothing on 1.4.7. `--settings` (1.5.25 help: session-only settings) was not tried.
- Print mode (`-p`): how it treats a prompt is not verified.
- Consequence: Needs you for agy from the status line is right only when `tool_confirmation_pending` is true. Where agy skips prompts there is nothing to report.

## 3. A hook command that fails, times out or is missing

- Documented: the hooks page says nothing about it, nor about malformed JSON. Default timeout is 30 s per handler.
- Measured on 1.4.7 (`2026-10-26-antigravity-hooks.md`, A1 and A3):
  - `PreToolUse` with exit 1, invalid JSON, a timeout, or a command that doesn't start (a misquoted path): the tool is blocked ("command failed: exit status 1", "failed to unmarshal result ... via protojson"). A misquoted bridge blocked every tool call until it was fixed.
  - `SessionStart`, `PreInvocation`, `PostInvocation`, `Stop`: the failure is logged (`failed to call custom ... hook`) and the turn goes on.
  - `PostToolUse` failure: not measured.
- Consequence: `PreToolUse` is the one dangerous entry, since its failure stops the tool. A wait signal that avoids it (the status line Marshell already chains, plus `PostToolUse`) cannot block agy. If a `PreToolUse` entry stays, it must exit 0 with empty stdout even when Marshell is down. Removing the permission entry follows the config-write rules (preview, backup, undo); a left-behind entry whose bridge is gone would block every tool call.
- The status line: a failing command shows a "Statusline Error" block on each run (1.4.7), and the docs say it stops after 30 consecutive failures.

## 4. What Marshell installs today

`crates/core/src/agents/antigravity/hooks.rs` writes to `config/hooks.json`: `PreToolUse` (matcher `.*`, the permission role, timeout 600) and the status events `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`, plus the status line chain in `settings.json`. `status.rs` already raises a limited "Waiting for you in the terminal" from `tool_confirmation_pending`, shown over live status since e99c48f. With the permission entry gone, that flag is the whole signal for agy.

## Not verified

- Everything about hooks and the status line on 1.5.25 (only the docs and `--help` were read). Re-check the empty-answer rule, the failure table and the flag's timing before relying on them.
- The docs say the status line runs through `sh -c`; on 1.4.7 hooks and the status line ran through `cmd /c` on Windows. Not checked on 1.5.25.
- The hooks page was read through a summarising fetch, not verbatim. The changelog pages (`/docs/cli/changelog` gave 404) and `agy changelog` were not read.
- What a person's own refusal in agy's prompt sends, and whether the bell reaches the pty stream.
