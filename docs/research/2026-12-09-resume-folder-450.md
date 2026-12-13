# Which folder Resume must start in (#450, spec #400)

Research for the owner's local session, 2026-12-09. Read-only: no code, no branch, no PR.

**Question.** When a harness's resume command runs from a subfolder of the folder the conversation started in, or from another folder, does it find the conversation? Which folder must the command run in, and how can Marshell learn that folder from the harness's own files or hook payloads?

**Sources and versions.**
- Claude Code 2.1.341: the docs at code.claude.com (`sessions.md`, `cli-reference.md`, `hooks.md`, `permissions.md`, fetched 2026-12-09), `CHANGELOG.md` on anthropics/claude-code, and tests of the real binary against a scratch `CLAUDE_CONFIG_DIR`. Model calls were pointed at a dead port, so nothing reached an API.
- Codex CLI 0.175.0: the openai/codex source at commit `5e9ddf4a` (2026-12-09), and tests of the npm build against a scratch `CODEX_HOME`.
- Antigravity: the docs at antigravity.google (`cli/conversations`, `cli/commands/resume`, `cli/reference`), plus one secondary guide. agy can't run in this container, so nothing here was tested.

## Short answer

| | Found from a subfolder or another folder? | What happens there | Folder Resume must use | Where Marshell learns it |
|---|---|---|---|---|
| Claude Code | Yes, since 2.1.223. Earlier versions said "No conversation found". | It resumes silently, but in the wrong folder: that folder's settings, hooks, MCP servers, CLAUDE.md and trust apply. | The session's primary working directory: the launch folder, or the target of the last `/cd`. | The folder that `transcript_path` sits under. The hook's `cwd` alone is wrong. |
| Codex CLI | Yes. Rollouts aren't stored by folder. | A blocking "Working directory · resume" picker appears, unless `tui.resume_cwd` is set in the person's config. | The rollout's `session_meta.cwd`. It is fixed per thread, because `/cd` forks a new thread. | The first line of the rollout (`session_meta.payload.cwd`). |
| Antigravity | Not documented. One secondary source says another project's conversation "only comes back by id". | Unknown. | The workspace agy was launched in. | `~/.gemini/antigravity-cli/cache/last_conversations.json`, or the status line's `workspace.project_dir`. **Needs a live check.** |

The safest launch line for each harness:
- `claude --resume <id>`, started in the session's primary directory.
- `codex resume -C <session_meta.cwd> <id>`. With `-C`, no picker appears, whatever the person's config says (tested).
- `agy --conversation <id>`, started in the conversation's workspace.

## 1. Claude Code

### How lookup works

- Transcripts live in `~/.claude/projects/<project>/<session-id>.jsonl`. `<project>` is the working directory with every non-alphanumeric character turned into `-`. A name over 200 characters is cut and gets a hash, and `CLAUDE_CODE_PROJECT_DIR_NAME` can replace the name (sessions.md, "Where transcripts are stored").
- The key is the exact launch folder, never the git root. I tested this in a git repo: `claude -p --continue` from `g/sub` started a new session under `-tmp-cct-g-sub` and didn't pick up the one in `g`.
- `--resume <id>`: "Claude Code searches the current project directory and its git worktrees, then every other project on this machine. Before v2.1.223, the ID search covered only the current project directory and its git worktrees" (cli-reference.md). The cross-project search resolves an ID only when exactly one project holds it. Otherwise it reports `No conversation found with session ID: <id>` (sessions.md).
- `--continue` is folder-exact. From `proj/sub` and from `other` it started a fresh session (tested).

### What happens from a subfolder or another folder (tested, 2.1.341)

- `claude --resume <id>` from `proj/sub`, `proj/sub/deeper` and `other` found the conversation, in both `-p` and interactive mode, with no hint and no prompt. The session runs in the folder it was launched from: the header shows `/tmp/cct/other`, and the new transcript lines carry `"cwd":"/tmp/cct/other"`.
- The lines are appended to the original file under `-tmp-cct-proj`. The file isn't moved.
- So the conversation is found, but it runs with the wrong folder's project settings, permission rules, hooks, `.mcp.json`, CLAUDE.md, skills and workspace trust (permissions.md, "Move the session to another directory", lists what is tied to the folder). The system prompt recorded on the first request is kept until compaction (cli-reference.md, "System prompt flags in resumed conversations"), so the model can still be told the old folder.
- The hook payloads in that run are misleading:
  - `SessionStart` (source `resume`) reported `cwd=/tmp/cct/other` and a `transcript_path` under `-tmp-cct-other/` that **doesn't exist**.
  - `SessionEnd` reported the real path.
  - `CLAUDE_PROJECT_DIR` was `/tmp/cct/other`.

### Why the folder Marshell stores today can be wrong

`note_event` (`crates/core/src/history/recorder.rs:219-236`) stores the hook body's `cwd`, and `server/history.rs:631` starts Resume there. But "the `cwd` field … is … the new directory after Claude runs `cd`" (hooks.md, the note under "Reference scripts by path"). So after Claude's Bash tool runs `cd src`, a Stop event records `…/proj/src`. Resume then starts Claude in the subfolder, which is the problem above.

`/cd` moves the session (sessions.md: "relocates it to the new directory's project storage"). I tested it:
- the `.jsonl` file moved from `-tmp-cct-proj/` to `-tmp-cct-proj-sub/`, and a `relocated` line was written;
- `SessionEnd` then carried the new `transcript_path` and `cwd=/tmp/cct/proj/sub`;
- `CLAUDE_PROJECT_DIR` stayed `/tmp/cct/proj`;
- **`/cd` didn't fire `CwdChanged`.** That event is only for a shell `cd` (hooks.md, "CwdChanged").

A sidecar that keeps an older `transcript_path` after a `/cd` points at a file that is gone. The History route then refuses with the "no longer has this conversation" message.

### How Marshell can learn the right folder

- **Best:** the session's primary directory is the folder whose project name equals the folder name that holds `transcript_path`. Take the hook's `cwd` and walk up its ancestors, itself included, until `sanitize(ancestor) == basename(dirname(transcript_path))`. `sanitize` turns each non-alphanumeric character into `-`.
  - This covers a Bash `cd` into a subfolder and a `/cd`.
  - When nothing matches (Claude ran `cd` outside the project, a path over 200 characters, or `CLAUDE_CODE_PROJECT_DIR_NAME`), keep the folder recorded before.
  - The Windows form (`C:\Users\x` → `C--Users-x`) should be confirmed on the PC.
- **Next best:** `CLAUDE_PROJECT_DIR` in the hook bridge's environment. It is the launch root, but it doesn't follow `/cd`.
- Take `transcript_path` from Stop and SessionEnd, never from a `SessionStart` with `source: resume`, which can name a file that doesn't exist.

## 2. Codex CLI

### How lookup works (source)

- Rollouts sit in `~/.codex/sessions/YYYY/MM/DD/rollout-<time>-<id>.jsonl`, not by folder.
- `codex resume <id>` reads the thread by its ID through the app server (`tui/src/lib.rs`, `lookup_session_target_with_app_server`), so the ID is found from any folder.
- `--last` and the picker filter by the current folder unless `--all` is given (`cli/src/main.rs`, `ResumeCommand`).
- The thread's folder is `session_meta.cwd`. `state/src/extract.rs`, `apply_turn_context`, uses the turn context's cwd only when that is empty, and `rollout/src/metadata.rs` sets the folder from `session_meta.meta.cwd`.
- Codex's `/cd` doesn't change a thread's folder: `fork_thread_for_directory_change` starts a new thread with a new ID (`tui/src/app/working_directory.rs`).

### What happens from another folder (source and test)

- `tui/src/session_resume.rs`, `resolve_cwd_for_resume_or_fork`, compares the current folder with the session's folder after `canonicalize`.
- When they differ and `tui.resume_cwd` is unset, Codex shows a blocking picker. Tested from `proj/sub`, the screen read:

  "Working directory · resume — Session = latest cwd recorded in the resumed session, Current = your current working directory — 1. Use session directory (/tmp/cx/proj) 2. Use current directory (/tmp/cx/proj/sub) 3. Always use session directory 4. Always use current directory"

- With `tui.resume_cwd = "session"` it uses the session's folder silently. With `"current"` it runs in the wrong folder silently. Options 3 and 4 write that setting into the person's `config.toml`.
- `-C/--cd <dir>` makes the mode `Current`, with `-C`'s folder as current (`effective_resume_cwd_mode`). Tested: `codex resume -C /tmp/cx/proj <id>` started from `/tmp/cx/other` resumed in `/tmp/cx/proj` with no picker. Run from `proj` itself, there was no picker either.

### How Marshell can learn the right folder

- Read `session_meta.payload.cwd` from the first line of the rollout (the hook's `transcript_path`). Marshell's importer already reads that line.
- The hook body's `cwd` is usually the same, but tool hooks may report the tool's working directory: `hooks/src/schema.rs` has `workspace_cwd`, "the hook owner's workspace directory before workdir or cd".
- Launch Resume with `-C <that folder>` as well as starting in it. Then a person's `tui.resume_cwd` or a path written differently (case, `\\?\`, a WSL share) can't bring up the picker or switch the folder.

## 3. Antigravity (docs only: needs a live check)

- **Storage is flat:** `~/.gemini/antigravity-cli/brain/<conversationId>/`. Marshell's notes `docs/research/antigravity-notes/README.md` and the guide at codeagentswarm.com both say there's no folder per project and no working-directory field in the transcript.
- **`-c`/`--continue` is scoped to the workspace.** "Antigravity CLI scopes conversation histories directly to your current working directory" (cli/conversations). The cache `~/.gemini/antigravity-cli/cache/last_conversations.json` maps "absolute workspace directory paths with their most recently active conversation ID" (cli/commands/resume).
- **`--conversation <id>`** "Resume a previous conversation by ID" (cli/reference). The docs don't say whether it works from another folder or a subfolder, or which workspace the resumed session then uses. Marshell's own check (A8 in `docs/research/2026-10-26-antigravity-hooks.md`) resumed by ID, apparently from the same folder, and no `SessionStart` fired.
- **What Marshell records now:** `recorder.rs:219-224` takes the folder from `registry.cwd_of_tab` (`registry.rs:1773`). That is the tab's launch folder (`spec.cwd`), because agy's `workspacePaths` is always empty. Once #400 lets a shell tab change folder before `agy` runs (#393's case), that folder is wrong.
- **Better sources, in order:**
  1. The key in `last_conversations.json` whose value is this conversation's ID.
  2. The status line's `workspace.project_dir` (or `cwd`). The keys are listed in A6.
  3. The tab's current directory when the first agy hook fires.

**Live check for the owner's PC, against scratch homes.** In `C:\tmp\p`, start `agy`, say one thing, `/quit`. Then run `agy --conversation <id>` from `C:\tmp\p\sub` and from `C:\tmp\other`. Note:
- whether it resumes, or asks something first;
- which folder the header or status line shows (`workspace.project_dir`, `cwd`);
- what `last_conversations.json` holds afterwards;
- whether a later `agy -c` in `C:\tmp\p` still finds it.

## What this means for #450

The folder Resume types `cd` into must be the conversation's own folder, as above, not the hook's last `cwd` and not the tab's launch folder. A Resume typed in a subfolder doesn't fail loudly:
- Claude runs in the wrong project;
- Codex stops at a picker that Marshell's "accept only when armed" rule would leave sitting there;
- agy is unknown.

So the guard that checks "the recorded directory is gone" should check the corrected folder.
