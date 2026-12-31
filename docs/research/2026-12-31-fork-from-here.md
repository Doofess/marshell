# Fork from here: starting a session that holds a conversation up to a chosen message

- Date: 2026-12-31. For issue #726 (owner's comment of 2026-12-31) and #392 (rulings of 2026-12-26).
- Question: how can StackADE start a new session that holds a conversation only up to a chosen message, in each supported harness, with the original left as it is?
- Versions on this PC: Claude Code 2.1.358, `codex-cli` 0.180.0, `agy` 1.6.7.
- No harness session was started. No harness home or conversation file was read or written. The one command that writes (`codex app-server generate-json-schema`) ran with `CODEX_HOME` set to a scratch folder.
- Marks: **this PC** = what the installed program printed or holds; **documented** = vendor docs, source or changelog, with the URL.

## Answer

| Harness | A command in its own screen | A call StackADE can make | A flag on the interactive launch | Cut copy |
| --- | --- | --- | --- | --- |
| Claude Code | By hand, in two steps (`/rewind` and `/branch`), needs a probe | Yes: Agent SDK `forkSession(id, {upToMessageId})`; the result opens with `claude --resume <new id>` | None | Yes, and it is what Anthropic's own SDK does |
| Codex CLI | By hand: `/fork`, then `Esc Esc` in the fork | Yes: app server `thread/fork` with `lastTurnId`; the result opens with `codex resume <new id>` | None | Not needed |
| Antigravity | By hand: `/fork`, then rewind the fork | Yes: `agy acp` `session/fork` with a message id; opening it with `agy --conversation <new id>` needs a probe | None | Not found (store format not documented) |

**This changes the premise of the 2026-12-26 ruling** ("it will only be a Claude feature"): Codex and Antigravity each have their own documented call that forks from a chosen point. Neither is a plain command-line flag. Codex works by whole turns, Antigravity forks after the turn of a chosen reply.

In all three cases StackADE would do two steps: make the fork (a call or a file), then open a terminal tab that resumes the new id.

## Claude Code (2.1.358)

### Flags and screen commands

- `claude --help` has `--resume`, `--continue`, `--fork-session` and `--session-id`, and nothing that names a message (**this PC**).
- `--resume-session-at <message id>` exists but is hidden. The program's own strings say it needs `--resume` and is "Ignored outside print mode" (**this PC**, read from `claude.exe`). The SDK option `resumeSessionAt` is "Resume session at a specific message UUID" (**documented**, https://code.claude.com/docs/en/agent-sdk/typescript). So it does not serve the terminal.
- `--resume` also takes the absolute path of a `.jsonl` transcript (**documented**, https://code.claude.com/docs/en/sessions and https://code.claude.com/docs/en/cli-reference).
- `/branch [name]` copies the conversation at the point where it is run and switches into the copy; the original is unchanged (**documented**, https://code.claude.com/docs/en/commands, .../sessions). It takes no message. `/fork` now makes a background session of the whole conversation.
- `/rewind` (or `Esc Esc`) lists the person's prompts. "Restore conversation" rewinds to before the chosen prompt and puts its text back in the input box; "Restore code and conversation" also reverts files (**documented**, https://code.claude.com/docs/en/checkpointing). It rewinds the same session, not a copy. Rewound messages can return if you exit before sending a prompt. Whether `/rewind` then `/branch` leaves a copy without them needs a probe.
- VS Code has "Fork session from here" and claude.ai/code (Remote Control) can "fork from an earlier message" (**documented**, .../checkpointing, https://code.claude.com/docs/en/remote-control). Neither is the terminal.

### The SDK call

- `forkSession(sessionId, { upToMessageId, title, dir })` copies the transcript into a new session "up to and including the message with this `uuid`"; the original is unchanged. Python: `fork_session(..., up_to_message_id=...)` (**documented**, https://code.claude.com/docs/en/agent-sdk/typescript and .../python).
- It takes the session UUID and a message `uuid` from the transcript, not `message.id`.
- It makes no model call: it reads one file and writes another (**documented**, source below).
- It needs Node or Python with the SDK. StackADE can instead do the same transform itself.

### A cut copy: what makes it valid

From Anthropic's implementation, `_build_fork_lines` in https://github.com/anthropics/claude-agent-sdk-python/blob/main/src/claude_agent_sdk/_internal/session_mutations.py (read at `main` on 2026-12-31):

- Keep only lines of type `user`, `assistant`, `attachment`, `system` and `progress` that have a `uuid`. Drop `isSidechain` lines.
- Cut **by position in the file**, inclusive of the chosen `uuid`.
- Give every line a new `uuid`; remap `parentUuid` and `logicalParentUuid`; skip `progress` lines in the parent chain and do not write them.
- Set the new `sessionId` on every line, add `forkedFrom: {sessionId, messageUuid}`, and set the last line's timestamp to now (that is how the leaf is found on resume).
- Remap the kept-message lists in `compactMetadata` (`preservedMessages`, `preservedSegment`); leave them when the cut is at or before the anchor.
- Carry `content-replacement` entries over; remove `teamName`, `agentName`, `slug`, `sourceToolAssistantUUID`.
- Add a `custom-title` line ("<title> (fork)"). Write `<new id>.jsonl` beside the original, failing if it exists.
- File-history snapshots are not copied: the fork cannot restore code to points before it.

What it does **not** handle, so StackADE must choose the cut point with care:

- **Tool calls without results.** An `assistant` line holds one content block (`2026-10-23-claude-transcripts.md`), so a cut on a `tool_use` line leaves it without its `tool_result`. Nothing in the fork code repairs that. Cutting at the last line of a turn avoids it.
- **Rewound branches.** The file is a tree, and a cut by position keeps abandoned branches that lie before the cut. `/branch` had a bug of this kind ("tool_use ids were found without tool_result blocks", fixed in 2.1.122; https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md).
- **Subagent transcripts and `tool-results/` files** live in the original session's folder and are not copied by this code. What the fork does when the original is deleted or swept (30 days by default) is not known.
- The format is "internal to Claude Code and changes between versions" (**documented**, .../sessions). A StackADE copy of this transform can break on any release.

### Included message and files

| Route | Chosen message | Which messages can be chosen | Files in the project |
| --- | --- | --- | --- |
| `forkSession` / cut copy | Included | Any line: the person's or the reply's | Untouched |
| `/rewind` | Excluded (its text returns to the input box) | The person's prompts only | Kept or restored, by the choice made |

"Fork from here" on a prompt therefore has two readings: with the prompt (cut at it, leaving it unanswered) or before it (cut at the line before). The owner has to choose.

## Codex CLI (0.180.0)

### Flags and screen commands

- `codex fork [SESSION_ID] [PROMPT]` has no option for a turn or message; neither has `codex resume --help` (**this PC**).
- `/fork` forks the current chat whole (**documented**, https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/slash_command.rs).
- `Esc Esc`, then `Left`/`Right` and `Enter`, **reverts the current thread in place** before the chosen prompt and puts the prompt back in the composer (**documented**, https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/tui/src/app_backtrack.rs). So on its own it changes the original. After `/fork` it changes only the fork (not yet seen running). A steering message inside a turn cannot be chosen.

### The app server call

- `thread/fork` (in the schemas this version generates, **this PC**): `threadId` (the same id as `codex resume`) and `lastTurnId` ("fork through, inclusive") are in the schema without `--experimental`. A turn in progress cannot be `lastTurnId`. `beforeTurnId` ("fork before, excluding that turn and all later turns") and `path` (a rollout file, marked UNSTABLE) appear only with `--experimental`, so a client has to opt into the experimental API for them.
- Turn ids are already in the rollout (`task_started.turn_id`, see `2026-10-24-codex-rollouts.md`).
- A persistent fork writes its own rollout at once, with no turn run (**documented**, source comment in https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/src/request_processors/thread_processor.rs). `ephemeral` must stay false.
- For a paginated source (every file on this PC on 2026-10-24) the fork **references** the source's history and does not copy it (**documented**, test `thread_fork_creates_reference_backed_paginated_thread` in https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/tests/suite/v2/thread_fork.rs). The source stays as it is; what deleting the source does to the fork needs a probe.
- `thread/rollback` has been removed; `thread/revert` replaces a thread's history with the prefix before a turn, in place (**documented**, https://github.com/openai/codex/blob/rust-v0.180.0/codex-rs/app-server/README.md). It is not what StackADE needs.
- `codex app-server` is marked experimental in `--help` (**this PC**).

### Included message and files

- The unit is a whole turn: the prompt, its tool calls and the replies together. `lastTurnId` includes the chosen turn, `beforeTurnId` excludes it.
- Files: `thread/fork` has no file parameter. `thread/revert` states "It does not revert local file changes" (**this PC**, schema description).

## Antigravity (1.6.7)

### Flags and screen commands

- `agy --help` has `--conversation <id>` (aliases `--resume`, `-r`) and `--continue`, and no fork flag or message flag. It lists the subcommand `acp` (**this PC**).
- `/fork` (`/branch`) clones the history "up to the current turn" into a new conversation; `/rewind` (`/undo`) removes the chosen prompt and everything after it, in place, and **in the CLI also undoes file changes**. `Esc Esc` (transcript mode, or the inline picker) rewinds "without touching your files" (**documented**, https://antigravity.google/docs/cli/conversations/). So `/fork` then `Esc Esc` rewind gives the result by hand. Since 1.5.32 a fork's revert cannot undo files from before the fork point (**documented**, https://github.com/google-antigravity/antigravity-cli/blob/main/CHANGELOG.md).

### The ACP call

- `agy acp`: `session/fork` "starts a new session from a copy of an existing conversation"; clients that support fork points "can also fork from a specific agent message". Sessions saved by the CLI are listed; those of the App or IDE are refused (**documented**, https://antigravity.google/docs/cli/acp/).
- Since 1.5.28: `agent_message_chunk` and `agent_thought_chunk` updates carry a step-keyed `messageId`, and `session/fork` honours `_meta.jetbrains.air.fork.messageId` "to branch after the turn containing that message" (**documented**, changelog). 1.6.0 fixed per-turn forks failing on some conversations. The `_meta` key is a vendor extension, described only in the changelog.
- StackADE would get the `messageId` by replaying the session with `session/load`, or would have to work out the step key (format not documented).

### Included message and files

- ACP: the whole turn of the chosen **reply** is included. A prompt cannot be named; "before this prompt" is the previous reply.
- `/rewind`: the chosen prompt is excluded.
- Files: a fork copies the conversation, not the checkout (**documented**, conversations page). ACP's page says nothing about files being restored.

### Cut copy

Not found. Searched: the conversations, reference and ACP pages and the changelog; `antigravity-notes/04-transcripts-and-status.md` covers only the hook transcript (`transcript.jsonl`), which is not documented as what a resume reads. The store was not looked at on this PC.

## Claude Desktop's own feature

- **Not found in Anthropic's documentation.** Searched: https://code.claude.com/docs/en/desktop (no "fork" or "rewind" match in the page's Markdown), the docs site's search for "fork from here desktop", and a web search limited to Anthropic's domains.
- The one trace is a user's request in Anthropic's repository, https://github.com/anthropics/claude-code/issues/49954 (closed): it calls the action **"Fork from here"**, in the Desktop app's Code mode, on a message, and says the fork keeps the same working directory. It does not say whether the chosen message is included. This is a user's report, not Anthropic's word.

## Needs a probe

Each needs a real session, in a scratch project with scratch harness homes, after the owner's go.

1. **Claude, the fork by file.** Hold a two-turn conversation where turn 1 uses a tool. Call `forkSession` with the uuid of turn 1's last line (or write the same transform). Run `claude --resume <new id>`, ask "what did I last ask?". Pass: only turn 1, no API error, the original's hash unchanged.
2. **Claude, cut points.** Repeat with the cut on a prompt line, on a `tool_use` line, after a compaction, and in a conversation that was rewound once.
3. **Claude, a cut file outside the home.** Put the copy in another folder, `claude --resume <absolute path>`, send one prompt, and see which file grew.
4. **Claude, by hand.** `/rewind` to a prompt, "Restore conversation", then `/branch` before sending anything. See whether the branch holds the rewound messages, and what the original shows on its next resume.
5. **Claude, subagents.** Fork a conversation with a subagent and a large tool result, move the original aside, resume the fork.
6. **Codex.** Start `codex app-server`, send `initialize`, then `thread/fork {threadId, lastTurnId}`; run `codex resume <new id>`. Check the history ends at that turn, the source rollout's hash, whether sign-in was needed, that a fork works while the source's TUI is open, and what `codex delete <source>` does to the fork.
7. **Antigravity.** Start `agy acp`, `session/load` the id, note the `messageId`s, `session/fork` with `_meta.jetbrains.air.fork.messageId`, then `agy --conversation <new id>`. Check the history, the original and the files.

## Changes to earlier notes

- `2026-10-24-codex-rollouts.md` found forks only through `codex fork` and a forked sub-agent. 0.180.0 also forks at a turn through the app server, and a paginated fork references its source instead of copying it (that note saw a copy in a 0.163.0 sub-agent file).
- #726 and #392 say Codex and Antigravity have no fork from an entry. Both do, through `app-server` and `acp`, as above.
