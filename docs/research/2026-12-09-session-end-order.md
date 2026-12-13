# Does a harness send session-end before the next session-start when the person switches conversations?

- Date: 2026-12-09. Windows 11 Pro 10.0.26300.
- Versions on this PC: `claude --version` printed `2.1.340 (Claude Code)`; `codex --version` printed `codex-cli 0.174.0`; `agy --version` printed `1.5.25`.
- Claim labels: **read** (docs, changelog or source, not run), **proven** (observed running). Nothing below is proven: a live probe needs a login in a scratch `CLAUDE_CONFIG_DIR` / `CODEX_HOME`, and no credential file may be copied, so the probes were skipped. Every answer is read from primary sources.

## Answer

| Harness | Switch | Old session ends first? | Events in order |
| --- | --- | --- | --- |
| Claude Code | `/resume` (incl. picker) | Yes (read; order implied, not worded) | `SessionEnd reason:"resume"` then `SessionStart source:"resume"` |
| Claude Code | `/clear` | Yes (read; same caveat) | `SessionEnd reason:"clear"` then `SessionStart source:"clear"` |
| Claude Code | `/compact` | No end at all | `PreCompact`, `PostCompact`, `SessionStart source:"compact"`; no `SessionEnd` |
| Codex CLI | `/new`, `/clear`, `/resume` | **No** | `SessionStart` (`startup`/`clear`/`resume`, mapping unproven) with no `SessionEnd` for the old thread; its `SessionEnd reason:"other"` comes later, if ever |
| Antigravity | any | No end hook exists | `SessionStart` only |

So Marshell can rely on end-before-start for Claude `/resume` and `/clear`, must treat `/compact` as one continuing session, and cannot rely on it for Codex: there a switch leaves the old session open and the new one looks nested. Confidence: Claude `/resume` and `/clear` medium-high (documented reasons plus a timeout that applies to the switch, but no sentence says "before"); Claude `/compact` high; Codex medium-high (docs and source agree, not run); Antigravity high.

## Claude Code (read)

- **Reason values**, https://code.claude.com/docs/en/hooks (fetched as `.md` 2026-12-09), SessionEnd section: `clear` "Session cleared with `/clear` command"; `resume` "Session switched via interactive `/resume`"; `logout`; `prompt_input_exit`; `other`. There is no `compact` reason. (`bypass_permissions_disabled` is listed as removed in v2.1.234.)
- **Source values**, same page, SessionStart section: `startup` (new session), `resume` ("`--resume`, `--continue`, or `/resume`"), `clear` (`/clear`), `compact` ("Auto or manual compaction"), `fork` (`--fork-session`, `/fork` background copy, `/branch`, move to background).
- **Order evidence for `/clear` and `/resume`.** The docs never say "SessionEnd runs before SessionStart". The evidence is: a `SessionEnd` reason exists for exactly these two switches; "SessionEnd hooks have a default timeout of 1.5 seconds. It applies when you exit, run `/clear`, or switch sessions with interactive `/resume`" (a timeout budget on the switch means the switch waits for the hooks); and the changelog (https://raw.githubusercontent.com/anthropics/claude-code/main/CHANGELOG.md) lists "Fixed `SessionEnd` hooks not firing when using interactive `/resume` to switch sessions" under 2.1.79 and "Fixed failing hooks showing nothing: ... SessionEnd at `/clear` and `/resume`" under 2.1.327, plus an older "while a SessionStart, UserPromptSubmit, PreToolUse or SessionEnd hook runs, the spinner says so with elapsed time". Inference: the old session's end hooks are awaited (up to the budget) before the new session's start hooks. Marshell should still tolerate a timed-out or failed end hook: a hook that overruns is cancelled, so an end can be lost.
- **`/resume` at launch** (`claude --resume`, `--continue`): the docs describe only `SessionStart source:"resume"`; there is no old session in that process, so no `SessionEnd`. `--fork-session` gives `source:"fork"`.
- **`/compact`**: the lifecycle diagram on the hooks page puts `PreCompact` and `PostCompact` in the loop; after compaction a `SessionStart` runs again ("When `SessionStart` fires again later in the session, after `/clear` or a compaction"). Compaction is the same session, so there is no end. The docs do not say whether `session_id` is kept on `/compact`; not found in the hooks page or changelog (searched "compact" with "session_id"/"SessionStart").
- **Not proven:** the exact order was not captured from a running Claude. A probe needs a login.

## Codex CLI (read; source plus docs)

- **Hooks exist.** `SessionStart` and `SessionEnd` are both events. Already proven on this PC in `docs/research/2026-10-24-codex-hooks.md` (0.163.0): `SessionStart` has `source:"startup"` and fires with the first prompt; `SessionEnd` has `reason:"other"` on `/quit`.
- **Values**, https://learn.chatgpt.com/docs/hooks (redirect from developers.openai.com/codex/hooks): `SessionStart` sources `startup`, `resume`, `clear`, `compact`, `fork` ("A forked thread uses `source: "fork"`. Resuming a thread with supplied history still uses `source: "resume"`"; after compaction, hooks matching `compact` run before the next model request). Source file `codex-rs/hooks/src/events/session_start.rs` (main) has `SessionStartSource` with the same five strings.
- **`SessionEnd` reason is always `other`.** The docs: "For now, `reason` is always `other`"; source `codex-rs/hooks/src/events/session_end.rs` has `const SESSION_END_REASON: &str = "other"`. So Codex cannot say a session ended because of a switch.
- **When `SessionEnd` fires**, per the docs: archiving or deleting an open conversation, Codex closing normally, or a conversation idle for 30 minutes and not open in any connected client. "Switching away or calling `thread/unsubscribe` doesn't end the session right away, so the hook doesn't fire immediately." It is root-only (never for subagents; `run_session_end_hooks` in `codex-rs/core/src/hook_runtime.rs` returns early for sub-agents) and runs during teardown with a 1 s default, 3 s maximum timeout.
- **Slash commands**, `codex-rs/tui/src/slash_command.rs`: `/new` "start a new chat during a conversation", `/clear` "clear the terminal and start a new chat", `/resume` "resume a saved chat", `/fork`, `/compact`. All four exist.
- **What the TUI does to the old thread**, `codex-rs/tui/src/app/session_lifecycle.rs`: `/new` and `/clear` go through `start_fresh_session` then `adopt_fresh_session` ("Start a fresh in-memory session while preserving resumability via persisted rollout history"); `/resume` goes through `resume_target_session` then `activate_prepared_session_after_clear`. Both detach the old thread from the UI (`detach_idle_threads_for_navigation`, listener aborted or parked); the visible code does not call `thread_unsubscribe` or any shutdown on it and never mentions `SessionEnd`. (The fetch read only the first 100,000 of 100,902 characters, and `detach_idle_threads_for_navigation` was not shown.)
- **Conclusion:** after `/new`, `/clear` or `/resume` the new thread's `SessionStart` runs while the old thread is still open; the old `SessionEnd` comes on quit, archive, or the 30 minute idle rule. The end can come after the new start, or when the process exits.
- **Not found:** where the TUI sets the pending start source for `/new`, `/clear` and `/resume` (so which `source` each gets is unproven; `hook_runtime.rs` only reads it). Searched `hook_runtime.rs`, `session_lifecycle.rs`, `slash_commands.rs`. Also not proven by a run.

## Antigravity (read plus existing proven note)

- Official events, https://antigravity.google/docs/hooks.md: `SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`. No session-end event. `SessionStart` "Fires once when a new conversation session starts, before the first model invocation"; `Stop` "Fires when execution terminates", meaning the execution loop (per turn), not the session. The page does not mention `/clear`, resume or switching. Confirms #429.
- Proven on this PC in `docs/research/2026-10-26-antigravity-hooks.md` (agy 1.4.7): `SessionStart` fires once on a new conversation and **not** when `--conversation <id>` resumes one. No source or reason field was recorded.
- Not tested: an in-TUI new-conversation or resume command in agy 1.5.25 (needs a login; agy may only be run through the agy-ask script, which is not a probe of hooks).

## Where this changes an existing note

- `2026-10-24-codex-hooks.md` says `SessionEnd` is `reason:"other"` on quit; this note adds that it is also the only value ever, and that a conversation switch does not fire it.
- `2026-10-26-antigravity-hooks.md` is unchanged; the docs confirm no end event.

## Open

- Run Claude `/resume`, `/clear`, `/compact` and Codex `/new`, `/resume` with a recorder hook in a logged-in scratch home to prove the order and the Codex `source` values.
