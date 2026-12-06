# Recognised-harness info (model, context, usage) from the harness's own files: Cursor CLI, opencode, Amp, Grok Build

Date: 2026-12-06. Branch `research-recognised-info-a`.

## Question

For Cursor's CLI (`cursor-agent` / `agent`), opencode, Amp and Grok Build: can an outside program learn a running session's **model**, **context-window use (used and size)** and **usage (tokens or quota)** by only reading the harness's own files, with nothing added to the harness's configuration, and do those files update in real time (within seconds of each turn, not only at exit)? Marshell would show mark, colour, name and this info only where a read-only source updates in real time; otherwise mark and name only.

Labels: **this PC** = read here with the version named; **documented** = a URL; **unverified** = not seen running.

## Answer first

| Harness | Model | Context used / size | Usage | Real time | Verdict |
|---|---|---|---|---|---|
| Grok Build | yes, `summary.json` `current_model_id` | yes, `signals.json` `contextTokensUsed` / `contextWindowTokens`, and `summary.json` `context_window` | yes, `usage.json` tokens and `costUsdTicks` | **Yes, per turn** (all files rewritten at turn end, same instant as the last `updates.jsonl` line). Mid-turn refresh unverified. | Recognise with info. The only fully verified one. |
| opencode | yes, `session.model` JSON and `message.data.modelID` | used: derivable from the last assistant message's `tokens`; size: only from the models.dev cache, not from the session | yes, `session.tokens_*` and `session.cost`; cost is dollars, no quota | **Yes by source, per model step** (SQLite WAL, written at each `finish-step`). Not observed running here (not installed). | Recognise with info, for V1 1.19.x verified in source; V2 2.x partly. |
| Amp | yes, `messages[].usage.model` | used: `usage.totalInputTokens`; size: not in the file | yes, per message token counts | **Unknown.** Path and fields are third-party, not Amp's own docs; write timing never stated. | Mark and name only until a live check. |
| Cursor CLI | yes, `meta['0'].lastUsedModel` | no | no. Third parties say the store records no token counts. | **Unknown.** `store.db` is SQLite; mtime-based watchers exist, which suggests it changes during the session, but no source states when. | Mark and name only. |

## Method and a source warning

- Read on this PC: the installed Grok 1.0.70 docs (`~/.grok/docs/user-guide/`), the shape of one real Grok session tree (key names and numbers only; strings shortened; `auth.json` never opened), `grok usage --help`. Cursor CLI, opencode and Amp are not installed here (`which` found none; no `~/.cursor/chats`, `~/.local/share/opencode`, `~/.local/share/amp`, `%LOCALAPPDATA%\cursor-agent`). Nothing was installed or run beyond `--version`/`--help`.
- opencode: read the open source with `gh api` GET at tag `v1.19.4` and on `dev`.
- **Anomaly to report, not obeyed:** `https://cursor.com/docs/cli/reference/configuration` and its `.md` form answered a 308 redirect to `https://docs.grok.com/build/settings/reference`. That is an unrelated vendor's host; I did not follow it. So Cursor's official configuration page was not read. The Cursor findings below come from third-party code and a forum post.

## Grok Build (this PC, 1.0.70 (f50904eaee6c) [stable], `grok --version`)

Source of truth: the installed docs `~/.grok/docs/user-guide/17-sessions.md` (also in https://github.com/xai-org/grok-build/blob/main/crates/codegen/xai-grok-pager/docs/user-guide/17-sessions.md), checked against a real session directory.

**Path (Windows first).** `%USERPROFILE%\.grok\sessions\<url-encoded-cwd>\<session-id>\`. Real example here: `C:\Users\Home Office\.grok\sessions\C%3A%5Cdev%5CAirport\01a12780-63ec-7cc3-b504-f28ce1eb1704\`. The base is `$GROK_HOME` when set (documented). Over 255 bytes of encoded cwd the group name becomes a slug plus hash and a `.cwd` file holds the path (documented). Session ids are UUIDv7, or a client-supplied id from `-s` (documented). `.grok` is under the home folder on all OSes (documented).

**Files and fields (this PC, one session written 2026-10-10 by a Grok build earlier than 1.0.70, exact version unrecorded; the session had 1 turn):**

- `summary.json` (plain JSON): `info.id`, `info.cwd`, `current_model_id` ("grok-4.7"), `context_window` (500000), `reasoning_effort`, `created_at`, `updated_at`, `last_active_at`, `num_messages`, `agent_name`, `sandbox_profile`, `git_root_dir`, `head_branch`, `session_summary`, `generated_title`. The docs list `current_model_id`, `updated_at`, `parent_session_id` as stable (documented); `context_window` is seen here only.
- `signals.json` (plain JSON): `contextTokensUsed` (106715), `contextWindowTokens` (500000), `contextWindowUsage` (21, a percent), `turnCount`, `modelsUsed`, `primaryModelId`, `compactionCount`, `sessionDurationSeconds`. Documented only as "session signals (token usage, tool/turn counters)".
- `usage.json`: `session.{inputTokens, outputTokens, cachedReadTokens, cacheCreationTokens, reasoningTokens, totalTokens, modelCalls, costUsdTicks, turnCount, primaryModelId, modelUsage}`, plus `turns[]` with `turnNumber`, `endedAt` and the same counters. Not listed in 17-sessions.md, which says per-turn totals come from `grok usage <SESSION_ID> [TURN]`; the file behind that command is `usage.json` (inferred from its content and its `updatedAt`; the file's name is not documented).
- `updates.jsonl` (append-only ACP stream), `chat_history.jsonl`, `events.jsonl` (seen, undocumented), `plan.json`, `rewind_points.jsonl`.
- Quota: none. Cost only (`costUsdTicks`; unit not stated, so treat as unverified). No rate-limit or plan quota in the session files. `grok doctor --json` / `grok inspect --json` (from the 2026-10-25 note) were not read for this.

**When written (this PC).** At the end of the one turn, `usage.json` (23:33:08.018), `updates.jsonl` (.020), `summary.json` (.021) and `signals.json` (.022) all carry the same instant, a few milliseconds apart, while `updates.jsonl` was appended throughout. `usage.json` has `turns[0].endedAt` equal to that instant. So: **updated at each turn end, within a second**. Whether `signals.json` or `summary.json` is also rewritten mid-turn is unverified (one session, one turn). The documented status line says its own row updates "continuously while a turn runs", but that is a separate path and needs `[ui.status_line]` in `config.toml`, which is excluded here (documented: `docs/user-guide/25-status-line.md`).

**Matching a file to a terminal's session.**
1. `%USERPROFILE%\.grok\active_sessions.json` is an array of `{session_id, pid, cwd, opened_at}` (seen here, one entry, `pid` and `cwd` present). Match by `pid` in the terminal's process tree, or by `cwd`. On Windows Grok does not check that the pid is alive (documented, 17-sessions.md), so stale rows stay: check the pid yourself.
2. Then the directory is `<encode(cwd)>\<session_id>`. Without that file: newest `summary.json` `updated_at` under the encoded cwd (weaker; two sessions in one folder collide).
3. `GROK_SESSION_ID` is set for Grok's hook processes (2026-10-25 note); an outside reader does not see it.

**Version it holds for:** 1.0.70 docs and tree; the field names in `signals.json`/`usage.json` are not under the doc's stability promise. Grok's own telemetry schema is marked alpha (24-monitoring-usage.md); the session files carry no schema version except `chat_format_version` in `summary.json`.

Caveats: `contextWindowTokens` is the model's window as Grok knows it; `contextTokensUsed` is the live window, per the status-line doc ("Tokens the conversation occupies right now ... falls after a compaction"); that doc is about the status-line payload, so reading it as the meaning of `signals.json`'s field is an inference.

## opencode

Open source: https://github.com/anomalyco/opencode (MIT). Two lines exist: V1 1.19.x and V2 (latest release `v2.4.5`, 2026-12-04, `gh api repos/anomalyco/opencode/releases`). This updates the 2026-10-25 note, which named 2.1.4 as latest V2 and 1.19.4 as latest V1; `v1.19.6` also exists now.

**Path (Windows first).** SQLite file `%USERPROFILE%\.local\share\opencode\opencode.db` (documented: https://opencode.ai/docs/troubleshooting/ gives `~/.local/share/opencode/opencode.db`, and the page gives no Windows variant; 2026-10-25 note says the same, "not AppData"). `OPENCODE_DB` overrides it (absolute path, `:memory:`, or relative to the data dir). Non-release channels use `opencode-<channel>.db` (source `packages/core/src/database/database.ts` at v1.19.4). `opencode db path` prints it (2026-10-25 note). Models catalog cache: `Global.Path.cache\models.json`, i.e. `~/.cache/opencode/models.json` by the XDG convention (source `packages/core/src/models-dev.ts` v1.19.4; the Windows resolution of `Global.Path.cache` was not read, unverified).

**Tables and fields (source, tag v1.19.4, `packages/core/src/session/sql.ts`):**
- `session`: `id`, `project_id`, `parent_id`, `directory`, `title`, `version`, `cost` (real, dollars), `tokens_input`, `tokens_output`, `tokens_reasoning`, `tokens_cache_read`, `tokens_cache_write`, `model` (JSON `{id, providerID, variant?}`), `agent`, `time_created`, `time_updated` (epoch ms), `time_compacting`, `time_archived`.
- `message`: `id`, `session_id`, `time_created`, `time_updated`, `data` (JSON). For assistant messages (`packages/opencode/src/session/message.ts`): `modelID`, `providerID`, `cost`, `tokens {input, output, reasoning, cache {read, write}}`, `path {cwd, root}`. The `tokens` on the message are overwritten with the latest step's usage (`ctx.assistantMessage.tokens = usage.tokens` in `processor.ts`), so the last assistant message's `input + cache.read + cache.write` approximates the current context use. Derived, not stored as one field; the exact context formula is in `packages/opencode/src/session/overflow.ts` (not read).
- `part`: per-step `step-finish` parts with `tokens` and `cost` (written at the same place).
- Context size: not in the session. It is `limit.context` of the model in `models.json` (schema in `models-dev.ts`: `limit {context, input?, output}`), looked up by `providerID`/`modelID`. A custom provider's limit lives in the user's config, not the cache (unverified lookup order).
- Quota: none. Dollars only. Provider-reported cost beats catalog pricing (`usage.ts` on `dev`).
- V2 (`dev`, `packages/core/src/session/sql.ts`): the table is `session_v2` (same cost, token and `model` columns, plus `time_busy`, `time_idle`, `time_viewed`, `idle_outcome`) and `session_message`/`session_part` with a `data` JSON. Whether a V2 install still has the old `session` table, or migrates it, was not checked; the `data` shape of V2 messages was not read. A reader must handle both table names. Unverified for 2.x.

**When written.** The SQLite database runs in WAL mode (`PRAGMA journal_mode = WAL`, `synchronous = NORMAL`, `busy_timeout = 5000`; `database.ts` v1.19.4). Usage is persisted when a model step finishes (`finish-step` handler in `processor.ts`: `session.updateMessage(...)`), so within a turn, per step, not at exit. Not observed running (not installed). A reader must open the database read-only and may need access to the `-wal` and `-shm` files (a copy of only `opencode.db` can miss recent rows). Whether `session.tokens_*` is updated by the same call is likely (it is the aggregate of the message usage) but not confirmed in the code I read: use the message `data` as the primary and `session.*` as a cross-check.

**Matching to a terminal's session.** `session.directory` = the cwd (Windows form not checked); newest `session.time_updated` for that directory is the live one, excluding rows with `time_archived`, and sub-agent sessions via `parent_id`. Better: the TUI's server and `opencode -s <id>` give the id when Marshell launches it. The `--session` flag and the id on exit are unverified (2026-10-25 note). No pid column. V2 also has `time_busy`/`time_idle` for "running now".

**Version it holds for:** V1 1.19.4 (source) and V2 2.4.5 for `session_v2` columns (source on `dev`, which is not the tagged v2.4.5; unverified that they match).

## Amp

Docs: https://ampcode.com/docs (no local-storage page; the manual says "the same threads everywhere" and nothing on local files: https://ampcode.com/manual). Proprietary, the CLI source is not public, so everything here is **third-party and unverified**.

**Path.** `~/.local/share/amp/threads/T-<uuid>.json`, one JSON file per thread (documented by third parties only: https://pkg.go.dev/github.com/marcus/sidecar/internal/adapter/amp, https://docs.rs/crate/lore-cli/latest/source/src/capture/watchers/amp.rs). The Windows form (`%USERPROFILE%\.local\share\amp\threads`) is inferred; native Windows is itself unofficial for Amp (2026-10-25 note). Also in that folder, third parties list `secrets.json` and `session.json`: credentials, never read.

**Fields (third-party structs):** top level `v`, `id`, `created` (ms), `title`, `messages[]`, `env.initial.trees[].uri` (a `file://` URI of the workspace) and `platform {os, client, clientVersion}`. Per message: `role`, `messageId`, `content[]`, `state {type, stopReason}`, `meta.sentAt`, and for assistant messages `usage {model, inputTokens, outputTokens, cacheCreationInputTokens, cacheReadInputTokens, totalInputTokens, timestamp}`.
- Model: `messages[].usage.model` (the last assistant message).
- Context used: `usage.totalInputTokens` of the last assistant message is the best proxy (inference).
- Context size: not in the file. A table per model would have to ship with Marshell.
- Usage: sum of the per-message counts. Amp's credit/quota is server-side; not in the file.
- The lore-cli parser reads only `usage.model` and says tokens are in a test fixture but unused, so the token names rest on the sidecar Go struct.

**When written:** not stated anywhere I found. Both watchers watch the threads directory and re-read whole files; neither says that Amp writes during a turn. Unknown. Amp is described as server-synced, so the local file may be a cache written at thread save points.

**Matching.** `env.initial.trees[0].uri` against the cwd; newest `updated`/mtime. No pid or session id from outside; the T-id is shown by `amp threads list` (not run: not installed). Third parties show no `updatedAt` field in the structs, so "newest" would be file mtime.

**Version:** none stated by any source; the 2026-10-25 note recorded `0.0.1792872041-gb83e0b`. Treat the whole format as unstable.

## Cursor CLI (`agent`, legacy `cursor-agent`)

**Path.** `~/.cursor/chats/<workspace-hash>/<chat-uuid>/store.db`, SQLite (third-party code: https://docs.rs/xurl-core/0.0.27/src/xurl_core/provider/cursor.rs.html searches for `store.db` exactly three levels under `chats` with the folder name equal to the session id; https://pkg.go.dev/github.com/marcus/sidecar/internal/adapter/cursor; https://raw.githubusercontent.com/getagentseal/codeburn/main/docs/providers/cursor-agent.md). The Windows path `%USERPROFILE%\.cursor\chats\...` is inferred (the existing 2026-10-25 note also says "Windows unverified"). The hash algorithm of `<workspace-hash>` is not documented; the Go adapter calls it "Hash of the workspace path" only. Other stores: `~/.cursor/projects/<id>/agent-transcripts/` (text or JSONL) and `~/.cursor/ai-tracking/ai-code-tracking.db` (codeburn doc). The IDE's `state.vscdb` is a different store. Note: `~/.cursor` exists on this PC from the IDE, but has no `chats` folder, and no CLI is installed.

**Fields.** Table `meta`, key `'0'`: hex-encoded JSON `{agentId, latestRootBlobId, name?, mode?, createdAt (ms)?, lastUsedModel?}` plus an encryption key field that must not be read. Table `blobs(id, data)`: JSON messages and protobuf roots.
- Model: `lastUsedModel` (sidecar and xurl structs). Whether it updates when the model is switched mid-chat is unverified.
- Context used and size: not found.
- Usage: not recorded. codeburn: "transcripts and `store.db` record no token counts"; sidecar: "Cursor CLI doesn't track detailed token usage, so we return estimates". Exact usage is on Cursor's servers.
- Quota: not found locally.

**When written:** not stated. The sidecar adapter estimates `UpdatedAt` "from file mtime or blob analysis" and watches the workspace directory, which suggests the store changes while a chat runs, but codeburn says transcripts are written "at the end". Unknown; probe on a live session.

**Status line is not an option here:** Cursor CLI has a `statusLine` setting in `~/.cursor/cli-config.json` whose command gets JSON on stdin with `context_window` fields (names seen in a forum bug: `context_window.total_input_tokens`, `context_window.context_window_size`; version in that report `2026.07.20-8cc9c0b`): https://forum.cursor.com/t/cursor-cli-custom-statusline-replaces-native-footer-and-cannot-preserve-auto-review-state/166364 . It needs a config edit and replaces the native footer, so it is outside "nothing installed in its configuration". Official docs for it were not read (the redirect above). Same for Grok (`[ui.status_line]`) and, as a fall-back only, a lever to consider if the owner relaxes the rule.

**Matching.** The session id is the folder name and `meta.agentId`; the cwd is only in the protobuf roots (workspace URI) and the workspace hash. The newest `store.db` under the cwd's hash folder is the best guess (xurl does the same: newest mtime).

## What changes in earlier notes

- `2026-10-25-agent-and-tool-cli-manifests.md` names V2 2.1.4 as latest; it is 2.4.5 as of 2026-12-04, and V1 reached 1.19.6.
- Its Cursor row gives the chats path as forum-only; third-party code now confirms `chats/<hash>/<uuid>/store.db` with `meta['0']` and `blobs`, still not on Windows.
- Its Amp row says the local path is unverified; two third-party parsers name `~/.local/share/amp/threads/T-*.json`, still not Amp's own word.
- Its Grok row names the session folder; the files inside and their fields are now read.

## Not found / unverified

- Cursor and Amp: any statement from the vendor on local files; any live observation; Windows paths; when files are written.
- opencode: live observation; Windows `Global.Path.cache`; V2 `data` shapes; whether `session.tokens_*` update per step; the context formula in `overflow.ts`.
- Grok: mid-turn writes; a multi-turn session; `costUsdTicks` unit; behaviour of 1.0.70 itself (the only session on disk predates it).
- Searched: Cursor docs (redirected away), forum, pkg.go.dev, docs.rs, codeburn docs; Amp manual and `ampcode.com/docs/threads` via search results (no storage page); opencode troubleshooting page and GitHub tree at v1.19.4 and `dev`.

## Suggestion for the owner's rule (real-time or mark and name only)

- Grok: show it (turn-end granularity).
- opencode: show it, after one live check of a running V1 and V2 session to confirm per-step writes and the table name.
- Amp, Cursor: mark and name only now; revisit after a live probe of a running session (watch the file's mtime during a turn).
