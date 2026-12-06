# Copilot CLI and Qwen Code: can model, context and usage be read live from the harness's own files?

Date: 2026-12-06. Read-only research plus two scratch probes. Nothing was written outside this note and a scratch folder (`%TEMP%\marshell-scout\copilot-qwen-live\`); `~/.copilot` was only listed (names and times), never opened.

Question: with no hooks, status line or config written, can an outside program learn a running session's model, context-window use (used and size) and usage (tokens, premium requests or quota) from the harness's own files, and do those files update within seconds of each turn rather than at exit?

Tags: **this PC** (version stated) = run or read here; **documented** = a URL; **unverified** = not seen.

## Answer

| | Copilot CLI 1.0.106 | Qwen Code 0.26.5 |
|---|---|---|
| Model, live | Yes. `session.start.selectedModel`, `session.model_change.newModel`, per-call `session.usage_record.usage.model` (this PC) | Yes. `assistant.model`, `user.executionContext.modelId` (this PC) |
| Context used, live | Approximate only. The exact event (`session.usage_info`: `currentTokens`, `tokenLimit`) is ephemeral and never reaches disk. Proxy: the last `usage_record.usage.inputTokens` | Yes. `assistant.usageMetadata.promptTokenCount` of the last assistant record (the figure Qwen's own ACP `usage_update.used` uses) |
| Context size, live | Partly. `usage_record.usage.maxPromptTokens` (128000 seen, but only with a BYOK fake model; real signed-in value unverified) | Partly. `assistant.contextWindowSize`, present for a model Qwen knows (1000000 for `qwen3-coder-plus`), absent for an unknown model name (this PC) |
| Tokens, live | Yes, per call: `usage_record.usage.{inputTokens,outputTokens,cacheReadTokens,cacheWriteTokens}` | Yes, per call: `usageMetadata`, and `<QWEN_HOME>/usage/token-usage-YYYY-MM.jsonl` |
| Premium requests / quota, live | No. Totals (`totalPremiumRequests`, `totalNanoAiu`) come only in `session.shutdown`. `quotaSnapshots` and `copilotUsage` fields exist per call in the schema, flagged internal, and are unverified signed in | No quota exists (OAuth free tier discontinued 2026-04-15, per the bundle). Tokens only |
| Real time | **Yes** for model and tokens, **no** for premium requests/quota, context size unverified | **Yes** for model, tokens, context used; context size only for known models |
| Session match | Session id, cwd, newest file; no pid file | Session id, cwd slug, newest file, and a pid in `<id>.runtime.json` (interactive only) |

Recommendation for the owner's rule ("show basic info only if a read-only source updates in real time"): both qualify for model and tokens. Qwen also qualifies for context used/size (known models). For Copilot, context percentage and premium requests are not available live; if the owner wants the full set, Copilot gets mark and name plus model and token count only.

## Copilot CLI 1.0.106

### Files and paths
- **documented / this PC**: the home is `%USERPROFILE%\.copilot` (Windows), `~/.copilot` elsewhere, or `COPILOT_HOME`. Per session: `<home>\session-state\<session-id>\events.jsonl`, `workspace.yaml`, `checkpoints\`, `files\` (this PC, in a scratch `COPILOT_HOME` run, `copilot -p`). Also `<home>\logs\process-<epoch-ms>-<pid>.log`, `<home>\session-store.db` (SQLite). Source of the layout: `docs/research/2026-11-06-copilot-cli.md` (lines 276-278, 356) and the run below.
- This PC's real `~/.copilot` (listing only): `config.json` (2026-09-21), `ide`, `installed-plugins`, `logs` (5 `process-*.log`, last 2026-12-06 15:20), `session-state` (holds only `.session-operation-locks`, empty). No session is on disk now, so no real-account file was read.
- macOS and Linux: same layout under `~/.copilot` (documented in the earlier note; not rechecked).

### Fields (schema `schemas\session-events.schema.json` in the 1.0.106 bundle, `%LOCALAPPDATA%\copilot\pkg\win32-x64\1.0.106\`)
- Persisted per call: `session.usage_record` -> `data.usage` {`model`, `modelDisplayName`, `inputTokens`, `outputTokens`, `cacheReadTokens`, `cacheWriteTokens`, `cost`, `maxPromptTokens`, `isByok`, `isAuto`, `copilotUsage`, `quotaSnapshots`, `accounting.sequence`}. The 13 recorded sessions in `crates/core/tests/fixtures/copilot/transcripts/1.0.106/` show `maxPromptTokens: 128000`, `cost: 0`, `aiCreditsStatus: "unavailable"`, with no `quotaSnapshots` or `copilotUsage` (a fake BYOK model). Signed-in values: **unverified**.
- Model: `session.start.data.selectedModel`, `session.resume.data.selectedModel`, `session.model_change.data.newModel` (an interactive start adds one with `source: "startup"`), `assistant.turn_end.data.model`.
- Ephemeral, never on disk (schema `ephemeral: const true`): `session.usage_info` {`tokenLimit`, `currentTokens`, `systemTokens`, `conversationTokens`, `toolDefinitionsTokens`}, `assistant.usage`, `session.quota_observation`. This is why exact context and quota are not readable live.
- At exit only: `session.shutdown.data` {`totalPremiumRequests`, `totalNanoAiu`, `modelMetrics`, `currentModel`, `currentTokens`, `systemTokens`, `conversationTokens`, `toolDefinitionsTokens`, `accountingSnapshot.totalPremiumRequestCost`, `lastCallInputTokens`}. A killed or crashed session has none of it.
- `session.usage_checkpoint` (`totalPremiumRequests`, `totalNanoAiu`) is a persisted type in the schema, but it appears in none of the 13 fixtures and in neither probe run: when it is written is **unverified**.
- `workspace.yaml`: `id`, `cwd`, `name`, `created_at`, `updated_at`, `client_name`. In the probe it held `updated_at` 0.15 s after start and was not refreshed per turn, so it is no activity signal.

### When it is written (this PC, 1.0.106)
Probe: `copilot.exe -p readfile --allow-all-tools` against a local fake OpenAI server (BYOK env vars, `COPILOT_HOME` in scratch), call 1 returning a `view` tool call, call 2 delayed 12 s. The events file was polled every 0.7 s.
- At 1.7 s, while call 2 was still pending, `events.jsonl` already held `session.start`, `user.message`, `assistant.turn_start`, `session.usage_record`, `assistant.message`, `tool.execution_*`, `assistant.turn_end` and the next `assistant.turn_start` (29915 bytes).
- It stayed that size until call 2 returned, then grew to 34158 bytes at 13.9 s with the second `usage_record` and `session.shutdown`.
- So events append as they happen (within about a second), per model call, not at exit. The probe was headless; an interactive session uses the same session writer but was **not** probed here.
- Event timestamps in the fixtures are within 20 ms of each other per turn.

### Matching a file to a terminal's session
- Session id: the folder name and `session.start.data.sessionId`. `--session-id <uuid>` pre-names it; exit prints `Resume copilot --resume=<id>` (`2026-11-06-copilot-cli.md`, Q9). `/clear` starts a new id.
- cwd: `session.start.data.context.cwd`, `workspace.yaml` `cwd`. Several sessions in one folder are ambiguous; take the newest `events.jsonl` write time.
- pid: `logs\process-<epoch-ms>-<pid>.log` carries the pid in its name and, in this probe, a line `Workspace initialized: <session-id>`. That pairs a pid with a session id, but whether the pid is the `copilot.exe` that Marshell sees (VS Code's shim spawns it as a child) was not checked: **unverified**. The log file is not an events file and holds more text; reading one line is enough.
- `inuse.<pid>.lock` files in the `pkg` folder are package-cache holds, not session locks.

### Version
Everything above holds for 1.0.106 (this PC). The schema is large (707 definitions, 166 variants) and changes between releases; a reader must ignore unknown types. The reader `crates/core/src/agents/copilot/transcript.rs` already takes model from `session.start`, `session.model_change` and `assistant.message`, and `copilot/usage.rs` reads `events.jsonl` incrementally from a cursor for the Doctor, so the incremental-read machinery exists.

## Qwen Code 0.26.5

### Files and paths
- **this PC**: install `%LOCALAPPDATA%\qwen-code\qwen-code` (`bin\qwen.cmd --version` printed `0.26.5`, `manifest.json` target `win-x64`); not on PATH. No `~/.qwen` exists here, so everything below comes from a scratch `QWEN_HOME`.
- Home: `QWEN_HOME` itself if set, else `~/.qwen` (`2026-11-03-qwen-code-surfaces.md`). `projects/` moves with `QWEN_RUNTIME_DIR` or `advanced.runtimeOutputDir`.
- Conversation: `<home>\projects\<slug>\chats\<sessionId>.jsonl`, `<slug>` = cwd with each non-alphanumeric turned to `-`, lowercased on Windows (probe: `c--users-home-office-appdata-local-temp-...-proj`). Same layout on macOS and Linux (without lowercasing; source reading, not run).
- Per-call usage log: `<home>\usage\token-usage-YYYY-MM.jsonl` (new finding): one line per API response, `{sessionId, model, authType, source ("main" or a subagent such as "managed-auto-memory-extractor"), inputTokens, outputTokens, cachedTokens, thoughtsTokens, totalTokens, apiDurationMs, timestamp}`. Source: `chunk-ZG46H3KL.js` (`token-usage-` prefix); probe confirmed.
- Per-session summary: `<home>\usage_record.jsonl`, one line at session end: `sessionId`, `startTime`, `project`, `durationMs`, `models{<id>:{requests,inputTokens,...}}`, `tools`, `files`. At exit only (`persistSessionUsage`, `chunk-XBXDDFWT.js`); mtime 20:35:00 in the probe, after the last call.
- Pid sidecar: `<home>\projects\<slug>\chats\<sessionId>.runtime.json` = `{schema_version, pid, session_id, work_dir, hostname, started_at, qwen_version}`. Written by the interactive UI start (`startInteractiveUI`, `start-opentui-ui`), cleared on a session change and presumably at exit; **not written by `qwen -p`** (the headless probe left none). Interactive behaviour is from the source only: **unverified by a run**.

### Fields
- `assistant` record: `model`, `usageMetadata` {`promptTokenCount`, `candidatesTokenCount`, `thoughtsTokenCount`, `totalTokenCount`, `cachedContentTokenCount`}, and `contextWindowSize` when the content-generator config has one. Probe, fake model `fake-m` via `OPENAI_BASE_URL`: no `contextWindowSize`. Probe, same server with `OPENAI_MODEL=qwen3-coder-plus`: `"contextWindowSize":1000000` on both assistant records. So context size is there for models in Qwen's own table, or when `generationConfig.contextWindowSize` is set in settings; otherwise absent.
- Context used = the last main `assistant` record's `usageMetadata.promptTokenCount` (Qwen's ACP `usage_update` computes `used = promptTokenCount ?? totalTokenCount`, `acpAgent-HO52UOPA.js`). Skip records of subagents and the auto-memory extractor (`ui_telemetry` events with `subagentId`; their `assistant` records are not distinguished in this probe, so a reader should use the main chain, `promptId` without `#managed-...`). Detail on subagent assistant records: **unverified**.
- `ui_telemetry` system records: `qwen-code.api_response` {`model`, `input_token_count`, `output_token_count`, `cached_content_token_count`, `thoughts_token_count`, `total_token_count`, `duration_ms`, `auth_type`}, plus request lifecycle events.
- Model also in `user.executionContext.modelId` and `authType`; a `system` `session_model` record on a model switch (`qwen/transcript.rs` handles all three).
- No quota or premium-request concept. OAuth credentials sit in `oauth_creds.json` in the home: never to be read.

### When it is written (this PC, 0.26.5)
Probe: `qwen.cmd -p readfile --auth-type openai --yolo`, fake server, call 1 a `read_file` tool call, call 2 delayed 12 s; chat file polled every 0.7 s.
- At 9.3 s (call 2 still pending) the chat already held `user`, `attribution_snapshot`, `ui_telemetry` x4, the first `assistant` (with `usageMetadata`) and `tool_result`. It grew again at 20.8 s (second `assistant`) and at 32.9 s.
- The usage log gained its lines per call (timestamps 18:34:36, 18:34:48, 18:35:00 for requests at 18:34:36, :48, and the extractor at :00), so it is live as well.
- The file is append-only, one record per `appendFileSync` (source), so a reader that tails from a cursor sees each record within about a second. Headless only; interactive not run.
- The first record appears after the first prompt, not at launch (size 0 at 7.9 s, populated at 8.6 s); an idle new session has no file yet.

### Matching to a terminal's session
- cwd -> slug -> newest `chats\*.jsonl` by mtime; Qwen's own `qwen sessions list --json` does the same per folder.
- Session id from the file name or any record's `sessionId`; `--resume <id>` appends to the same file.
- Interactive: `<id>.runtime.json` gives pid and `work_dir` directly (source; unverified by a run). Matching that pid to the process Marshell sees (the launcher is `qwen.cmd` -> `node.exe`, the pid written is `process.pid` of the node process) needs a check.
- `/clear`, `/new` or resume change the session id; the runtime file is moved (source `isSessionTransition` branch).

### Version
All above holds for 0.26.5 (this PC). Records carry `version`, so a reader can gate on it. The source is open (QwenLM/qwen-code on GitHub) but was not fetched here; the bundle on this PC was read instead.

## Where this changes earlier notes
- `2026-11-03-qwen-code-surfaces.md` listed `contextWindowSize` on `assistant` records without saying it is absent for unknown models, and did not list `usage/token-usage-*.jsonl`, `usage_record.jsonl` or the `.runtime.json` fields.
- `2026-11-06-copilot-cli.md` Q8 treats the status line as the source of `context_window` and `cost.total_premium_requests`. Without a status line, those two are not on disk until `session.shutdown`.
- Marshell's readers (`copilot/transcript.rs`, `qwen/transcript.rs`) do not read usage tokens or context fields today; `usage_scan.rs` and `copilot/usage.rs` read only MCP and skill uses. No code reads the fields named above.

## Unverified and not found
- Copilot signed in with a real account: `usage_record` `copilotUsage`, `quotaSnapshots`, real `maxPromptTokens`, premium-request counts per call. No real session exists on this PC and none was started.
- Copilot interactive sessions (probe was `-p`); when `session.usage_checkpoint` is written; whether `inputTokens` includes cache reads.
- Qwen interactive: `.runtime.json` lifetime and pid meaning; whether the usage log is gated by a setting (read in source only as always on in the probe); Qwen's subagent `assistant` records.
- macOS and Linux paths beyond the layout statements above.
- Not searched: Copilot's online docs and changelog for a documented promise that `events.jsonl` is stable. The schema and runs are the evidence; GitHub's docs were not re-fetched for this note.
- Searched: the 1.0.106 bundle `schemas\session-events.schema.json`, `changelog.json` (matches for `usage_info`, `events.jsonl`: none relevant), the Qwen 0.26.5 `lib\chunks\*.js`, the repo's fixtures and notes, `~/.copilot` file names.

## Probe method (reproducible)
- Copilot: `copilot.exe -p readfile --allow-all-tools --no-auto-update`, env `COPILOT_HOME`, `COPILOT_CACHE_HOME` in scratch, `COPILOT_PROVIDER_BASE_URL=http://127.0.0.1:18765/v1`, `COPILOT_PROVIDER_TYPE=openai`, `COPILOT_PROVIDER_WIRE_API=completions`, `COPILOT_MODEL=fake-m`, `COPILOT_OFFLINE=true`.
- Qwen: `qwen.cmd -p readfile --auth-type openai --yolo`, env `QWEN_HOME` in scratch, `OPENAI_API_KEY=x`, `OPENAI_BASE_URL=http://127.0.0.1:18766/v1`, `OPENAI_MODEL` `fake-m` then `qwen3-coder-plus`, `QWEN_CODE_SKIP_UPDATE_CHECK_ONCE=1`.
- Both servers streamed SSE chat completions, with a 12 s delay on the second call so the file could be read mid-turn. Both real homes were untouched (the real `~/.copilot` was only listed; `~/.qwen` does not exist).
