# Codex 0.174.0 and Antigravity 1.6.4 hook events (issue #675)

- Date: 2026-12-26, about 03:36 to 03:55 local time.
- Versions: `codex-cli 0.174.0` (it offered 0.180.0, not taken) and Antigravity 1.6.4 (`agy --version` the same before and after). All recordings come from these two.
- Build: `main` at `b3e00e84` under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: `live-check.ps1 start -Scratch C:\lc-675 -CodexAuth -AgyAuth`. Onboarding: Claude Code's consent skipped, Codex's and Antigravity's allowed.
- Recording: beside Marshell's own entries, one more entry per event ran the bridge's `record` role (`cx\hooks.json`, and a `recorder` group in agy's `hooks.json`). The recorder was agy's status line before onboarding, so Marshell's status line chained to it.
- How it was driven: tabs made through the core's API, text typed through the session input route, Enter and Escape over CDP, the screen read through `peek`.
- Raw recordings: `C:\lc-675\recordings\<harness>\<version>\` (`all\` holds every file in its recorded name). Scrubbed with `scripts/scrub-fixtures.mjs`, named like the fixtures: `C:\lc-675\scrubbed\<harness>\<version>\`. A search of the scrubbed copy found no user name, token or real email address. It keeps the scratch paths, the made-up prompts and OpenAI's response ids.

## Codex: no difference in any recorded event

Recorded again: `SessionStart`, `UserPromptSubmit`, `PreToolUse` (shell and apply_patch), `PermissionRequest` (both), `PostToolUse` (both), `Stop` with a reply (`Stop-recap`), `Interrupt`, `SessionEnd`. Every one has the same field paths and JSON types as `hooks/0.163.0`. `permission_mode` was `default`, `tool_name` was `Bash` or `apply_patch`, `SessionStart.source` was `startup`, `SessionEnd.reason` was `other`.

So `mode_of` (`agents/codex/status.rs:11`) and `fold_event` (`:88`) read them as before.

- Not recorded again: `Stop.json`, the variant with `last_assistant_message: null`. Every turn here ended with a reply. `:106` reads a null as no recap.
- Sent by 0.174.0 and not in the set:

| Event | Fields beyond the common ones | Seen with |
| --- | --- | --- |
| `PreModelRequest` | `kind` (`sampling`, `foreground_compaction`), `request_id`, `attempt_number`, `thread_id` | every model call |
| `PostModelRequest` | the same, plus `status` (`completed`, `cancelled`), `error`, `token_usage`, `response_id` | every model call |
| `PreCompact`, `PostCompact` | `trigger` (`manual`) | `/compact` |

None has `permission_mode`. Marshell registers none of them, and `fold_event` would ignore each (`:115`). `PreCompact` and `PostCompact` were not provoked in the 0.163 spike, so they may not be new in this version.

- Not provoked: `SubagentStart`, `SubagentStop`.

## Antigravity: fields added, none that `fold_event` or `fold_statusline` reads changed

The six events (`SessionStart`, `PreInvocation`, `PreToolUse`, `PostToolUse`, `PostInvocation`, `Stop`) and the tools (`run_command`, `write_file`, `edit_file`, `read_file` inside and outside the workspace) are the same files as `hooks/1.4.7`. The binary names no other hook event.

### Hook bodies

| Field | Change | Read right by today's code? |
| --- | --- | --- |
| `cwd` | added, every event | Not read. |
| `hookEventName` | added, every event: agy now names its event | Not read. `fold_event` reads the bridge's `hook_event_name` (`agents/antigravity/status.rs:62`), and the bridge still adds it from `--event`. |
| `rootConversationId` | added, every event; equal to `conversationId` here (no subagent) | Not read. The session stays `conversationId` (`server/hook.rs:381`). |
| `toolCall.id` | added | Not read. |
| `result` | added on `PostToolUse` (the tool's output) | Not read. |
| `continuationActive` | added on `Stop` (`false`) | Not read. |
| `workspacePaths` | was `[]`, now holds the project folder | Not read. The comments at `server/hook.rs:227`, `:311` and `history/recorder.rs:328` say it is always empty, and no longer hold. |

`lastUserInput` is still sent. `toolCall.name` and `args` keys are unchanged, so `tool_phrase` and `tool_detail` (`status.rs:35`, `:47`) read them. `Stop.error` is still `""` on success (`:73`).

### Status line

| Field | Change | Read right? |
| --- | --- | --- |
| `model` while `initializing` | was `null`, now the model object | Yes (`status.rs:99`). The model shows one state earlier. |
| `context_window.context_window_size` while `initializing` | was `0`, now `1048576` | Yes: only `used_percentage` is read (`:102`). |
| `context_window.current_usage`, `exceeds_200k_tokens` while `working` | were set, now `null` in the recorded `working.json` (the first turn, before any usage) | Yes: neither is read. |
| `conversation_title` | added (`idle`, pending) | Not read. It is taken from the person's prompt and `strip_personal` (`agents/antigravity/mod.rs:35`) does not remove it: a question for the ticket. |
| `quota.3p-weekly` | gone; only `gemini-weekly` | No plan meter is read (`:103`). |
| `agent_state` | `authenticating`, `initializing`, `idle`, `working`, `tool_use` | Not read for state. |
| `tool_confirmation_pending` | still present only while a prompt shows | Yes (`:112`). |
| `cycle_mode` | now `auto` or `plan`, absent in the default mode (1.4.7: `accept-edits` only) | Not read. |

`authenticating.json` is new beside `statusline/1.4.7`. The state itself is in the 1.4.7 note.

## Antigravity `/resume`: the order

One agy process. `A` is the conversation in front, `B` an older one of the same folder.

| Time | What arrived | Conversation |
| --- | --- | --- |
| 03:50:11.407 | `SessionStart` | A |
| 03:50:11.480 | `PreInvocation` (`invocationNum` 0, `initialNumSteps` 1) | A |
| 03:50:13.563 | `PostInvocation` | A |
| 03:50:13.644 | `Stop` (`fullyIdle: true`) | A |
| | `/resume` opens the list: no hook | |
| 03:50:34.330 | status line, `idle`, `conversation_id` `""` (B picked) | none |
| 03:50:34.677 | status line, `idle` | B |
| | no hook at the pick | |
| 03:50:43.428 | `PreInvocation` (`invocationNum` 0, `initialNumSteps` 15), **no `SessionStart`** | B |
| 03:50:45.186 | `PostInvocation` | B |
| 03:50:45.254 | `Stop` (`fullyIdle: true`) | B |

The status line names B about 9 s before B's first hook. `/clear` behaves alike: its status line carried the new id before the first prompt, and `SessionStart` came with that prompt.

A core test for the registry can use the hooks alone: `SessionStart`/`PreInvocation`/`PostInvocation`/`Stop` of A, then `PreInvocation`/`PostInvocation`/`Stop` of B.

## What Marshell's row showed

| Moment | Codex | Antigravity |
| --- | --- | --- |
| Turn | "Working · Status Limited" | "Working · Status Limited" |
| Permission wait, shell and patch or file | Marshell's card in "Needs you" (Deny, Allow once, Answer in terminal), tab title "(1) Codex — Marshell", row still "Working · Status Limited" | agy's own prompt; the row read "Working" and then "Idle · Status Limited" while the prompt still waited. No card. |
| After "Answer in terminal", Codex's own prompt | "Wants Your Attention" | |
| Finished or interrupted turn | "Idle · Status Limited" | "Idle · Status Limited" |

The row's note read "Codex 0.174.0 is not one Marshell has recorded yet" and "Antigravity 1.6.4 is not one Marshell has recorded yet". No Done on either. Notifications were not observed.

So on Codex the approval card still appears on an unrecorded version, though the row does not say Needs you.

## Seen on the way

1. **A sign-in and a hook trust happened in the scratch Codex home without this check's input.** The first Codex tab showed Codex's sign-in screen: the copied sign-in was refused ("your refresh token was already used", 401). At 03:40:23 that Codex completed a browser sign-in (its own log: an oauth token exchange with a loopback callback), and at 03:40:39 `config.toml` held a `trusted_hash` for every entry. The check had sent that tab no key. The turns recorded here ran on that sign-in. The copy the check started from was a stale one of `~/.codex`'s, so the real Codex CLI may ask to sign in again; the check did not try it.
2. Before the sign-in was noticed, the check pointed the scratch Codex home at a local stand-in model for one tab. No prompt was sent to it, the entry was removed and the stand-in stopped. No recording comes from it.
3. A tab started with Marshell's "manual" mode opened agy 1.6.4 in its "Auto mode: edits & safe commands auto-approved". Two presses of Shift+Tab reached the default mode, and the Antigravity turns ran there.
4. With no tab left, the New terminal dialog opens with its prompt field focused. One Enter meant for a Codex tab started a Claude Code tab in the scratch home; it was closed at once, before any prompt.
5. Console: one Chromium issue ("A form field element should have an id or name attribute"), no error or warning.

## Stop

`live-check.ps1 stop` stopped the tree by PID (root 45584, 24 processes) and deleted the three copied sign-in files. The stand-in model (PID 43292) was stopped by PID. `~/.claude/settings.json` kept its modified time (2026-12-25 16:23:25). `C:\lc-675` is left in place.
