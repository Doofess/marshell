# Where each agent's temporary files go, and how the Files panel could show them (#240)

2026-12-31. Windows 11 Pro 10.0.26300. Claude Code 2.1.358, Codex CLI 0.180.0, Antigravity CLI 1.6.6. Code read at `35cb1906` (`origin/main`). No harness and no app was started.

**Question.** Beside a session's project folder, the Files panel should show what that session's agent makes in temporary folders (pictures above all). Where does each harness put them, how can StackADE learn the folder, and how should it be built?

## Answer

| Harness | A folder of its own per conversation | How StackADE learns it | What stays out |
|---|---|---|---|
| Claude Code | Yes: the scratchpad, under the system temp folder | `scratchpad_dir` in every hook payload and in the status line's (the second is observed only) | Anything written to `%TEMP%` or `/tmp` itself; sessions that get no scratchpad |
| Antigravity | Yes: `.gemini/antigravity-cli/brain/<conversationId>/`, with `scratch/` inside | `artifactDirectoryPath` in every hook payload | Files its commands write to the system temp folder |
| Codex CLI | **No temporary folder.** Only generated images have one: `<CODEX_HOME>/generated_images/<thread id>/` | Derived from the hook's `session_id` and `transcript_path` | **Everything its commands write to temp. There is no way to attribute those files.** |

**Recommended:** show the harness's own folder as a second root in the Files tree, "Agent's files" (option A). No watcher is needed: the tree already asks again every 2 s, so a picture that a script writes there appears, which no hook would report.

## Claude Code

- **Where.** `%TEMP%\claude\` on Windows, `/tmp/claude-<uid>/` or `$TMPDIR/claude-<uid>/` on Linux. Documented: <https://code.claude.com/docs/en/claude-directory> ("Session scratchpad directory").
- **One folder per conversation, two layouts.** `claude/<project>/<session id>/scratchpad` (documented; recorded fixtures of 2.1.302 and 2.1.305 in `crates/core/tests/fixtures/claude/`) and, on Windows, `claude\s\<12 digits>\scratchpad`. **this PC** (2.1.358): this scout's session has `claude\s\994895130971\scratchpad`, while the same session's `images\`, `tasks\` and `started\` are under `claude\456a9f0e802e52f8\<session id>\`. `claude.exe` names both shapes in one pattern. The changelog of 2.1.317 says Windows scratchpad paths stopped growing with the project's path length (<https://github.com/anthropics/claude-code/blob/main/CHANGELOG.md>); that the `s\` form is that fix is an inference. **The path can't be computed from the session id: take it from the payload.**
- **Hook field.** `scratchpad_dir`, a common input field since 2.1.257, "Absent when the session has no scratchpad or the temp directory is unavailable". Documented: <https://code.claude.com/docs/en/hooks#common-input-fields>. StackADE's recorded fixtures carry it on every event, on `statusline.json` (2.1.302), and on `SubagentStart` and `SubagentStop` with the parent's folder. No code reads it today (Grep of `crates/`: fixtures only).
- **Not every session has one.** Documented: only with a claude.ai sign-in, on the Anthropic API (not Bedrock, Google Cloud or Foundry), and with `enableArtifact` not `false`. An API-key session has no scratchpad.
- **Environment and launch.** `CLAUDE_CODE_SESSION_ID` is set in Bash, PowerShell and hook subprocesses (documented, <https://code.claude.com/docs/en/env-vars>). No variable gives a tool's shell the scratchpad path (**this PC**: none in this session's environment; `claude.exe` lists a `CLAUDE_CODE_SCRATCHPAD_DIR` whose use is unknown). `CLAUDE_CODE_TMPDIR` moves the whole temp tree at launch without touching config; `claude/` or `claude-<uid>/` is appended (documented, same page). StackADE doesn't need it, since the hook reports the path.
- **Other folders with pictures.** `images/` beside the scratchpad holds what the person pasted or attached, not what the agent made. Full-size copies of images that MCP tools return (browser screenshots, for one) are in `~/.claude/projects/<project>/<session>/tool-results/` (documented, claude-directory page).
- **Cleanup.** Claude Code's retention sweep deletes the scratchpad with the transcript (`cleanupPeriodDays`, default 30). `claude purge` leaves it. The OS may clear temp, for example at restart. Documented, same page.

## Antigravity

- **Where.** `<appDataDir>/brain/<conversationId>/`, `<appDataDir>` being `~/.gemini/antigravity-cli` for the CLI. The hooks page calls `artifactDirectoryPath` "the directory containing all conversation artifacts and screenshots" (<https://antigravity.google/docs/hooks>). StackADE's 1.4.7 fixtures show it as exactly `.../antigravity-cli/brain/<id>`.
- **Scratch files.** **this PC**, a system-prompt template inside `agy.exe` 1.6.6: "put one-off scripts, temporary data and intermediate outputs in `{{ArtifactDirectoryPath}}/scratch/` (persisted)". Other prompts in the binary use `<appDataDir>/scratch/...` (shared, not per conversation) and say the sandbox also allows `/tmp`. These are instructions to the model, not enforced.
- **Generated images.** Not documented (<https://antigravity.google/docs/cli/artifacts> names images and no folder). The binary has `generate_image.output_directory` and `save_to_parent_artifact_directory` settings, which suggests the artifact directory. **Unproven.**
- **Hook field.** `artifactDirectoryPath`, documented and in every recorded payload. A `--conversation` resume sends no start, but its model calls carry the field. A subagent has its own `conversationId`, so its own folder; `rootConversationId` ties it to the session (documented; no subagent is recorded).
- **The folder also holds `.system_generated/`, with the transcripts.** A listing must hide dot names there. Today the tree hides only `.git` (`tree.rs`, `entries_of`).
- **Launch.** No documented flag or variable moves the folder (**this PC**, `agy --help`: none; `--add-dir` only adds a workspace folder).
- **Cleanup.** No retention found. `agy conversations clean` "keeps user-facing artifact files" (<https://antigravity.google/docs/cli-conversations>). Whether it keeps `scratch/` is unknown.
- **Changes an older note:** `antigravity-notes/03-hook-bridge-protocol.md` shows `artifactDirectoryPath` as `.../antigravity-cli/artifacts`; it is `.../brain/<id>`.

## Codex CLI

Source at tag `rust-v0.180.0`, under <https://github.com/openai/codex/tree/rust-v0.180.0/codex-rs>.

- **No per-session scratch folder found** (searched `codex-rs` for scratch, session temp folders and `codex_home.join(`). Its commands use the temp folder of their environment; in `workspace-write` the sandbox grants `TEMP`/`TMP` on Windows and `/tmp` and `$TMPDIR` on Unix (`windows-sandbox-rs/src/resolved_permissions.rs`, `protocol/src/protocol.rs`).
- **Generated images** are saved as `<CODEX_HOME>/generated_images/<thread id>/<call id>.png` or `.gif` (`ext/image-generation/src/artifact.rs`, `tool.rs`, `app-server/src/extensions.rs`). With `tools.image_generation.storage = "workspace"` they go to `<cwd>/generated_images/` instead, which the project tree already shows.
- **How to learn it.** `CODEX_HOME` is the part of the hook's `transcript_path` before `sessions`; the folder name is the root thread's id, which is the hook's `session_id`. No payload field names the folder. A subagent's images would be under its own thread id (source reading, not run).
- **Environment.** Commands get `CODEX_THREAD_ID` and `CODEX_SESSION_ID` (`core/src/exec_env.rs`). Nothing names a folder.
- **Launch.** `CODEX_HOME` moves sign-in and config with it, so it is not a way. No other flag or variable for the image folder was found (**this PC**, `codex --help`).
- **Cleanup.** Nothing in the source was found that deletes `generated_images`, `thread-store`'s `delete_thread` included.
- **Side finding, not run:** the image tool's `PostToolUse` response appears to carry the picture as base64 (`core/src/tools/registry.rs`, `function_post_tool_use_payload`). Over 1 MiB, StackADE's bridge drops the whole call (`HOOK_BODY_LIMIT`). The design above doesn't depend on that event.

## What a hook doesn't see

A file a script writes is in no file-tool event: `agents::written` reads Claude's `Write`/`Edit`/`MultiEdit`, Codex's `apply_patch` and Antigravity's `write_file`/`edit_file` only. Watching or polling the folder finds it, **if it lands in the folder**. A script that writes to `%TEMP%` itself (or `/tmp`; **this PC**, `cygpath -w /tmp` in Git Bash prints the temp folder) is found by neither. Those files can't be told apart from other programs'. **this PC:** `%TEMP%` held 77,306 folders, so it must never be a root.

## StackADE's code today

- **Following written files:** `server/auto_open.rs` opens `.html` files from `agents::written`, only for the session the row follows (`Registry::folds_live`). The same gate fits this feature. Hooks and the status line already deliver both folder fields to the core.
- **Tree root:** `server/tree.rs` takes its root from `files::project_root(row, place)` and nowhere else; `TreeAsk.dir` is relative to it, and `find` enters no link.
- **Guard:** only the tree and the file list are bound to the project. `/v1/files/stat` and `/content` already read any absolute local path; they refuse network and device forms and unsafe links (`files.rs`, `checked_links`). So opening a scratchpad file needs no new permission, and `userfiles/guard.rs` lets one be saved too.
- **A second root is new ground, but small:** `Root::Plain(folder)` and `tree_with` work on any folder as they are. New are a root selector in `TreeRequest` (a name the core resolves, **never a path from the page**), the folders the core remembers per session, and a second tree state in the page (`useTree`). The name filter and the content search cover the project root only.

## Ways to build it

**A. The harness's own folder as a second root (recommended).** Claude's `scratchpad_dir`, Antigravity's `artifactDirectoryPath`, Codex's `generated_images/<thread>`.
- Catches: everything in those folders, script-made pictures included.
- Misses: files written to temp itself; Codex's scripts' files; Claude without a scratchpad or without StackADE's hooks and status line; MCP screenshots.
- Risks, and what holds them:
  - *Secrets.* A scratch folder can hold copied sign-ins or tokens (StackADE's own live checks copy `auth.json` into one). The panel lists names and opens a file only on a click; nothing goes to an agent or off the PC. Antigravity's `.system_generated` is hidden.
  - *A forged or wrong path* (a payload naming `C:\`). Accept only the expected shapes: `claude[-uid]/<project>/<uuid>/scratchpad` or `claude/s/<12 digits>/scratchpad`; `antigravity-cli/brain/<that conversation's id>`; a UUID under `generated_images`.
  - *Another session's files.* The folder is per conversation and taken only from the followed session's reports. Two terminals resuming one conversation would show the same folder.
  - *A huge folder.* The tree lists one level at a time, at most 5,000 entries.
- A terminal that runs `/clear` gets a new conversation and folder; keep every folder reported while the session lives. Nothing is stored, as the owner decided for restarts. In WSL the reported path is a Linux one; convert it as `auto_open` does.

**B. A list of files the file tools wrote outside the project.**
- Catches: a `Write` or patch anywhere, Codex included.
- Misses: pictures, which are almost always made by a script. It misses the owner's case.
- Risk: low.

**C. StackADE gives each terminal its own `TEMP`/`TMP`/`TMPDIR`.**
- Catches: whatever asks the OS for the temp folder, Codex's scripts included.
- Misses: hard-coded paths, Codex's images and Antigravity's `brain`. Whether Codex's shared background server would see the variables is unproven.
- Risk: changes the environment of everything the person runs in that terminal; build and installer files fill the folder; longer paths on Windows; StackADE has to clean up; per terminal, not per conversation.

**Recommendation: A.** Say in the UI, or in the docs, that Codex shows generated images only. Consider B or C only if the owner's missing pictures turn out to be outside these folders.

## Unproven

- That the owner's pictures are in the scratchpad. One example path from them would settle it.
- Antigravity's folder for generated images; a subagent's folder.
- Codex: the image folder and its hook event were read in source, not run.
- Whether a resumed Claude conversation keeps its scratchpad path (the hook reports it either way).
- Linux and WSL: paths are from docs and source; none was run.

## Probes

Read-only: `claude --version`, `codex --version`, `codex --help`, `agy --version`, `agy --help`; the environment of this session; folder names under `%TEMP%` and this session's scratchpad; byte searches of `claude.exe` and `agy.exe`; the Codex source and Claude Code changelog downloaded into the topic's scratch folder. Nothing under `~/.codex` or `~/.gemini` was listed or opened.
