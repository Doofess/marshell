# Fork from here, Claude Code: a cut copy opens and works, on every kind of cut point tried

- Date: 2026-12-31. For issue #726 (the owner's answers in its newest comment: Claude Code only for now; the fork holds the chosen message and everything before it, cut per message; StackADE may add a conversation file and never changes or deletes one).
- Question: does a Claude Code conversation cut after a chosen message, written as a new file beside the original, open and work with `claude --resume <new id>`?
- Covers probes 1, 2 and 5 of the "Needs a probe" list in `2026-12-31-fork-from-here.md` (the question numbered them 1, 2, 3 and 5; its 3 is the cut points, inside the note's probe 2). The note's probes 3, 4, 6 and 7 were not run.
- Versions: Claude Code 2.1.358, Windows 11 10.0.26300, `claude-agent-sdk` (Python) 0.2.205 installed in a scratch folder.
- **Observed** = seen on this PC in a real interactive session. **Read** = from a source, not seen running.

## Method

- Interactive `claude` under a headless Windows pseudoconsole (Python ctypes, no window), in a scratch project folder, in the signed-in test profile (`CLAUDE_CONFIG_DIR`). `--model haiku --effort low --setting-sources project,local --strict-mcp-config --no-chrome --permission-mode dontAsk` unless said otherwise, the probe's own hooks in a `--settings` file.
- The cuts were made with the SDK's `fork_session(id, up_to_message_id=...)`, run against the test profile. A few were written by hand, as said below.
- "What Claude knows": each prompt, reply, tool result and file held its own code word; the fork was asked to list every code word it had seen.
- A "message" here is one line of the transcript (one content block of a reply).

## Answer

Yes. Every cut below opened with `claude --resume <new id>`, took the next prompt with no API error, and knew nothing from after the cut (**observed**). No line with `isApiErrorMessage` in any of the 31 transcripts. The original's SHA-256 was the same before and after each fork and its use (where it was not running).

| Cut after | On open, the screen ends with | Next prompt | Claude knows |
| --- | --- | --- | --- |
| A reply's last line | the reply | works | up to the cut only |
| Text before a tool call | the text | works | up to the cut; not the tool's result |
| A `tool_use` line | the call, `Interrupted · What should Claude do instead?` | works | up to the cut; not the result |
| Its `tool_result` | the call as done | works | including the result |
| One of the person's prompts | the prompt, unanswered, empty input box | works | including the prompt |
| A thinking line | the lines before it | works | up to the cut |
| Parallel calls: first `tool_use` | `Read 1 file`, `Interrupted` | works | neither result |
| Parallel calls: first result, second call not yet written | `Read 1 file` | works | first result only |
| Parallel calls: second `tool_use`, first pair complete | `Read 2 files`, `Interrupted` | works | first result only |
| A reply after `/compact` | the compaction mark, the kept reply, the later messages | works | the summary and up to the cut |
| A reply before the compaction boundary (the one kept through it) | the history as it was before compacting | works | up to the cut |
| The `/compact` command line after the boundary | the compaction mark, `/compact` | works | the summary |
| The last reply of a conversation rewound once | the branch that was kept | works | the kept branch only, nothing rewound |
| A reply on the rewound (abandoned) branch | that branch | works | that branch |
| A text reply while an agent launched before it still ran | `Background agent "..." didn't finish before the previous session ended` | works | that the agent never replied |

## Findings

### A cut on the person's own prompt

- Not answered by itself: after more than 8 seconds idle, no `UserPromptSubmit`, `Stop` or `PreToolUse` hook had run and nothing new was drawn (**observed**). The probe cleared every `CLAUDE_CODE_*` variable; what `CLAUDE_CODE_RESUME_INTERRUPTED_TURN` does if it is set was not tried.
- On the next prompt Claude Code writes a synthetic assistant line `No response requested.` (model `<synthetic>`) after the old prompt, then the new prompt. It is not drawn on screen (**observed**). So Claude sees the old prompt as closed, and does not answer it along with the new one.

### A cut between a tool call and its result

- **No repair is needed on 2.1.358**: Claude Code repairs it itself on resume. In the fork's file it adds a `tool_result` for the dangling call, `is_error: true`, "[Tool call interrupted: the session ended before this call's result was recorded, so its outcome is unknown. Check whether it took effect before relying on it or running it again.]", then the `No response requested.` line (**observed**). The lines appear once a prompt is sent; opening and quitting added only `cost-state` lines.
- The fork did not run the call again (no `PreToolUse`).
- A repair of our own also works: one appended `user` line, `parentUuid` = the call's `uuid`, holding a `tool_result` with that `tool_use_id` and `is_error: true` (**observed**, one hand-written cut). It is the smallest repair if a later version stops doing it.
- The same kind of close-off is added after a cut that ends on a tool result or a prompt (the `No response requested.` line alone).

### The original

- Byte-identical after every fork and after using the fork (**observed**).
- **While the original was open and mid-turn** (a 75 s shell call running): two forks were made and used, one at an earlier reply and one on the running call's `tool_use` line. The original finished its turn normally, and its file holds no line with another session's id (**observed**). The fork on the running call showed `No result recorded for 1 call` and `Interrupted`, and did not run it.

### `/resume` and the name

- A fork is listed at once, before it has ever been opened (**observed**).
- With the SDK's `custom-title` line the name is `<the original's title> (fork)`; a fork of a fork is `... (fork) (fork)` (**observed**).
- A hand-written prefix copy without that line is listed under the original's `ai-title` (indistinguishable from the original), or, when the prefix holds none, under its `last-prompt` text (**observed**). So write a `custom-title`.
- A cut on a `forkSession` copy resumes with a new line `{"type":"derived-from", ..., "sessions":[{"id":<original>,"via":"fork"}]}` written by Claude Code, which therefore recognises `forkedFrom` (**observed**; the line type is documented nowhere I know of).

### What is lost

- **Subagent transcripts**: not copied; the fork has no folder of its own. The `Agent` call, its result and a finished background agent's notification are in the main file and stay (**observed**). A cut before a background agent's notification tells Claude the agent did not finish, even if it did in the original.
- **Large tool results** (a 69 KB output, kept in `<original id>/tool-results/`): not copied. The fork's line keeps the **absolute path into the original's folder**. With the original there, the fork read the file, in default permission mode with no prompt. With the original's file and folder renamed aside, the fork still opened, and the read failed with `File does not exist.`; only the 2 KB preview in the transcript remains (**observed**). Deleting or the 30-day sweep was not tried; the rename stands in for it.
- **Checkpoints**: in the fork, `/rewind` shows `⚠ No code restore` on the copied prompts and offers to restore the conversation only; prompts sent in the fork get checkpoints as usual (**observed**). The files in the project are not touched by forking.
- Other line types (`ai-title`, `mode`, `permission-mode`, `file-history-snapshot`, `last-prompt` and so on) are not copied by the SDK (**read**, the earlier note). Whether the permission mode carries over was not tested: every run passed it as a flag.

### A hand-written copy

A plain copy of the first N lines under a new file name, with the session id replaced and the `uuid`s kept, also opened, took a prompt and knew only up to the cut (**observed**, one cut on a reply). So StackADE does not need the SDK. It should still do what the SDK does (new `uuid`s, `forkedFrom`, `custom-title`), which is the shape Anthropic ships and Claude Code recognises. Change the `sessionId` **field** only: a text replace over the whole line would also rewrite the `tool-results` paths (the probe's copy had none).

## What the cut leans on

Seen in 2.1.358 transcripts and needed by the transform. If any of these fails, refuse to fork rather than guess.

1. The file is `<session id>.jsonl` in the project folder, one JSON object per line. The `user`, `assistant`, `attachment` and `system` lines carry `uuid`, `parentUuid`, `sessionId`, `timestamp` and `version`.
2. **Only** `user`, `assistant`, `system`, `attachment` (and `custom-title`, which the SDK writes with one) carry a `uuid` here; the SDK also allows `progress`, not seen. A line of another type with a `uuid` means a new kind of link in the chain: refuse.
3. Every `parentUuid` names an earlier line's `uuid`, or is null (held in all 31 files).
4. Tool calls are `tool_use` blocks with an `id`, answered by `tool_result` blocks with `tool_use_id`.
5. A compaction is a `system` line, `subtype: compact_boundary`, `parentUuid: null`, with `logicalParentUuid` and `compactMetadata.preservedMessages` / `preservedSegment` holding `uuid`s to remap, followed by an `isCompactSummary` line. Manual `/compact` keeps messages this way too (**observed**); the remapped ids resolved in the forks.
6. The resume follows `parentUuid` back from the last line, so abandoned branches earlier in the file are ignored (**observed** by the rewound cuts).
7. A `version` other than the ones tested is the cheapest signal: gate on it, as the transcript parser already does. The format is internal and changes between versions (**read**, https://code.claude.com/docs/en/sessions).

Read a source that is still being written by complete lines only.

## Where a cut may fall (for the builder)

- Any `user` or `assistant` line that is not a sidechain line: prompt, reply text, tool call, tool result. Cut inclusive, by position; no need to move the cut to the end of a turn.
- A tool call without its result opens as `Interrupted`. If the history view shows a call and its result as one entry, cut after the **result**, so the fork does not show a finished call as interrupted.
- Lines the view does not show as messages (thinking, compact summary, meta and command lines) need not be offered. A thinking line and a command line worked; the summary line itself was not tried.

## Not tested

An automatic compaction; a cut on the summary line; images and pasted text; `--resume` from another folder or with an absolute path outside the home (probe 3 of the earlier note); `/rewind` then `/branch` by hand (probe 4); print mode; any other version; an original actually deleted or swept; models other than Haiku.

## Changes to `2026-12-31-fork-from-here.md`

- "Tool calls without results ... Nothing in the fork code repairs that. Cutting at the last line of a turn avoids it": the fork code does not, but Claude Code 2.1.358 does on resume. No need to avoid it.
- "What the fork does when the original is deleted or swept is not known": with the original moved aside the fork opens and works; only the large results kept in the original's folder are gone.
- "Rewound branches ... a cut by position keeps abandoned branches": they are kept in the file and ignored on resume (no `tool_use` error seen; the rewound branch here had complete call/result pairs, so a dangling call on an abandoned branch was not tried).
