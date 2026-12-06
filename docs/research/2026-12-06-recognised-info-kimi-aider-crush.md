# Recognised-harness info for Kimi Code CLI, Aider and Crush: can model, context and usage be read from their own files, live?

Date: 2026-12-06. Branch `research-recognised-info-b`. Read-only research; nothing installed, no credential or token file read.

## Question

For each of Kimi Code CLI (Moonshot), Aider and Crush (Charm): can an outside program learn a running session's **model**, **context-window use (used and size)** and **usage (tokens or cost)** by only reading the harness's own files, with nothing installed in its configuration, and do those files update within seconds of each turn, not only at exit? Also: path per OS, fields, write timing, how to match a file to the session in a given terminal, and the version it holds for.

## Answer first

| Harness | Real time, no config change? | Model | Context used | Context size | Usage | Source |
|---|---|---|---|---|---|---|
| Kimi Code CLI 2.9.0 | **Yes** (documented in source, not observed on this PC) | yes, `wire.jsonl` | partly: `token_counting.*` `tokens` and per-call `usage.record`; derivation unverified | not in the session files; `max_context_size` in `config.toml` (a file that also holds provider credentials) | yes, tokens by model per call; no cost | `MoonshotAI/kimi-code` |
| Aider 0.86.x | **Yes for model, tokens and cost, via the chat history file, as text to parse.** The structured analytics log needs a launch flag. | yes, startup/`/model` announcement line | no | no (not written anywhere; only in the live `/tokens` output) | per-message tokens and **session cost** (no session token total) | `Aider-AI/aider` |
| Crush v0.105.0 | **Yes** (SQLite in WAL mode, saved after every agent step) | yes, `messages.model`, `provider`, `model_name` | yes, `sessions.prompt_tokens + completion_tokens` (current context, replaced each step) | no, not in the DB; from the provider model list (Catwalk) or config | yes, `sessions.cost` and the token columns | `charmbracelet/crush` |

So: **Crush gives all three except the context size; Kimi gives model and tokens with the same gap; Aider gives model, per-message tokens and cost only, and never the context numbers.** The context window size is the one field no harness writes next to the usage; a recogniser would need its own model table or to read the harness config.

Everything below is **documented** (source read at the URL given), not **this PC**: none of `kimi`, `aider` or `crush` is on this PC (`command -v` found none; `~/.kimi-code` and `~/.kimi` do not exist). Nothing was run, so every "real time" claim is from reading the writer code, not from watching a file change. Verify on a machine with each harness before building on it.

## Where this changes the existing note

`docs/research/2026-10-25-agent-and-tool-cli-manifests.md` lists Kimi Code CLI at 2.3.1 (2026-10-23), Aider `<git-root>\.aider.chat.history.md; no ids`, Crush v0.98.2. Current: Kimi Code CLI **2.9.0** (npm package version in `apps/kimi-code/package.json`; tag `@moonshot-ai/kimi-code@2.9.0`, a 2.9.1 canary exists 2026-12-04), Crush **v0.105.0** (2026-12-03), Aider unchanged (PyPI 0.86.2; `main` is `0.86.3.dev`, last commit 2026-05-22). The earlier note's "Aider: no ids" still holds. It does not say the files below carry usage; this note adds that.

## Kimi Code CLI (https://github.com/MoonshotAI/kimi-code, MIT)

Version: 2.9.0; wire protocol `1.5`, `min_protocol_version` 1.5 (`packages/agent-core-v2/docs/wire-manifest.d.ts`). The old Python `kimi-cli` (`~/.kimi`) is archived and is not covered.

**Files** (documented: `docs/en/configuration/data-locations.md`):
- Root `~/.kimi-code/`, so Windows `C:\Users\<name>\.kimi-code\` (`KIMI_CODE_HOME` relocates it).
- `sessions\<workspaceId>\<sessionId>\state.json`: session metadata. Fields from `SessionMeta` in `packages/agent-core-v2/src/session/sessionMetadata/sessionMetadata.ts`: `id`, `title`, `lastPrompt`, `createdAt`, `updatedAt`, `cwd`, `lastTurnReason` (`completed|cancelled|failed`), `agents`, `forkedFrom`, `version` (SESSION_META_VERSION 2). No model, tokens or context.
- `sessions\<workspaceId>\<sessionId>\agents\main\wire.jsonl`: the main agent's journal. First line `{"type":"metadata","protocol_version","min_protocol_version","created_at"}`; then one JSON object per line, `{"type": <record type>, ...payload, "time"}`. Sub-agents have `agents\agent-0\wire.jsonl` and so on.
- `session_index.jsonl` at the root: one record per session: `sessionId`, `sessionDir`, `workDir`, `projectRoot` (only when it differs).
- `locks\sessions\<sessionId>.lock`: JSON with `version`, `token` (`<pid>:<uuid>`), `pid`, `hostname`, `startedAt`, `clientIdentity` (`node-fs/sessionLockService.ts`). It exists while a client holds the session.
- Workspace bucket: implicit `wd_<slug>_<first 12 hex of sha256 of the project root>`; managed `wm_<uuid>`. Worktrees and subdirectories share the main checkout's bucket.

**Fields in `wire.jsonl`** (from `wire-manifest.d.ts`, protocol 1.5):
- Model: `llm.request` has `model`, `provider`, `modelAlias`, `thinkingEffort`, `kind` (`loop|compaction|prediction`). `profile.bind` and `config.update` carry `modelAlias`.
- Usage: `usage.record` has `model`, `usage` (`TokenUsage`: `inputOther`, `output`, `inputCacheRead?`, `inputCacheCreation`, `raw?`) and `usageScope` (`session|turn|prediction`). `context.append_message` also carries `message.usage`. There is no cost field; Kimi's plan quota is separate (`PlanUsageCard`, `packages/oauth/src/managed-usage.ts`, not read).
- Context used: `token_counting.measured|rebased|truncated|turn_recorded` each carry `length` and `tokens` (`turn_recorded` also `turnId`). The CLI's own context figure comes from `packages/core/src/llm/context-usage.ts` (last recorded usage `grandTotal` plus an estimate of later messages). That these record types equal "context used" is my reading of the names: **unverified**.
- Context size: not in the wire manifest. Config `[models."<alias>"] max_context_size = <n>` in `~/.kimi-code/config.toml` (`docs/en/configuration/providers.md`). That file also holds provider settings that may include credentials, so a reader must parse only the `models` tables, and SCOPE.md may bar it entirely. Whether the wire's `changeNotifier.snapshot.modelPool` (typed `object|null`) holds the size is **unverified**.

**When written**: each record is appended through `AppendLogStore.append`, which calls `scheduleFlush` with `queueMicrotask`, so the flush starts in the same tick, with no timer or exit-only write (`packages/core/src/store/append-log.ts`; `packages/agent-core-v2/src/persistence/backends/node-fs/appendLogStore.ts` extends it). `.changeset/journal-turn-ended-commit-boundary.md` says the turn-ended event is published "before disk flush", so the disk write follows within the same turn end. Expected latency: milliseconds after each LLM call and turn end. **Not observed.**

**Matching a file to a terminal**:
1. `session_index.jsonl` `workDir` equals the terminal's cwd (several sessions can share it); newest `state.json` `updatedAt` or newest `wire.jsonl` mtime among them.
2. Exact: the `.lock` file's `pid` is the `kimi` process; walk up the PTY's child process tree to match. The session id is also readable when launched with `--session <id>`.
- The bucket name is derived from the project root, so a reader needs the exact derivation (slug rule unverified) or should scan the index instead.

## Aider (https://github.com/Aider-AI/aider, Apache-2.0)

Version: 0.86.2 on PyPI (2026-02-12); source read at `main` (`__version__ = "0.86.3.dev"`, last commit 2026-05-22). Source files: `aider/io.py`, `aider/coders/base_coder.py`, `aider/args.py`, `aider/main.py`, `aider/analytics.py`.

**Files**:
- `.aider.chat.history.md`: default `<git-root>\.aider.chat.history.md`, else `.aider.chat.history.md` in the cwd (`args.py` `default_chat_history_file`). `--chat-history-file` overrides it. It is per project, **not per session**: each launch appends a `# aider chat started at <time>` header (`io.py` line 336), so several concurrent sessions in one repo interleave.
- `.aider.input.history` (typed inputs only), `.aider.llm.history` only with `--llm-history-file` (raw LLM messages, no usage).
- Analytics: `--analytics-log <file>` writes JSONL `{"event","properties","user_id","time"}`. It is off unless that flag is given, so it is a launch flag, not zero-config. Keeping it off configuration means Marshell could add the flag at launch; whether that counts as "nothing installed" is the owner's call. The `message_send` event holds `main_model`, `weak_model`, `editor_model`, `edit_format`, `prompt_tokens`, `completion_tokens`, `total_tokens`, `cost`, `total_cost` (`base_coder.py` `show_usage_report`). Events are written even when Posthog/Mixpanel opt-in is declined (the log branch in `Analytics.event` is independent of the `mp`/`ph` handles), but this is a code reading, **unverified**.

**Fields in the chat history** (every `io.tool_output` call is appended as a `> ` blockquote line, `io.py` `append_chat_history`):
- Model: the startup announcement `> Aider v0.86.x`, `> Model: <name> with <edit_format> edit format` (or `Main model:` plus `Editor model:` and `Weak model:`), re-emitted after a model or mode switch (`main.py` lines 1042, 1174-1180; `get_announcements` in `base_coder.py`). A reader must track the last such line. If startup output is suppressed or the first lines are cut, the model is unknown.
- Usage: after each response `> Tokens: 5.2k sent, 312 received. Cost: $0.02 message, $0.05 session.` (adds `, N cache write` and `, N cache hit`). Numbers are **per message**, with k/M abbreviations (`format_tokens`); only the **cost** is cumulative (`$x session`). The cost part is absent when the model has no price data. No session token total is written; a reader sums messages.
- Context used and size: **not written**. `max_input_tokens` is only shown by `/tokens` and in an error (`Input tokens: ~N of M`); a reader would need litellm's model table. The nearest proxy is the last message's sent tokens, which is the prompt size of the last call.

**When written**: `append_chat_history` opens the file in append mode, writes and closes on every call. The usage line is written by `show_usage_report` right after each model response. So yes, per turn. **Not observed.**

**Matching**: by cwd / git root only. Within a file, the last `# aider chat started at` header begins the latest session. With two live sessions in one repo, tell them apart by nothing in the file (no id, no pid). File mtime tells "is some session active here".

## Crush (https://github.com/charmbracelet/crush, FSL-1.1-MIT)

Version: v0.105.0 (2026-12-03). Schema from `internal/db/migrations/*.sql`; writers in `internal/agent/agent.go`.

**Files**:
- `<data dir>\crush.db` (SQLite, WAL mode: `journal_mode=WAL`, `synchronous=NORMAL`, `busy_timeout=30000` in `internal/db/connect.go`; files `crush.db-wal` and `crush.db-shm` sit beside it).
- Data dir: `--data-dir` / `CRUSH_DATA_DIR` / config `options.data_directory`; else the nearest existing `.crush` found walking up from the cwd to the project boundary; else `<cwd>\.crush` (`internal/config/load.go` `setDefaults`). Per project, same on every OS (`.crush` in the project), not under `%APPDATA%`.
- Global (not session data): `GlobalConfigData` is `%LOCALAPPDATA%\crush\crush.json` (Linux and macOS `~/.local/share/crush/crush.json`); cache `%LOCALAPPDATA%\crush\cache` (`GlobalCacheDir`). These are config files and are not needed here. They may hold keys; do not read.

**Fields**:
- `sessions`: `id`, `parent_session_id`, `title`, `message_count`, `prompt_tokens`, `completion_tokens`, `cost`, `summary_message_id`, `todos`, `channel`, `updated_at`, `created_at` (Unix seconds), plus an estimated-usage flag (column name unverified; set by `session.EstimatedUsage`).
- `messages`: `id`, `session_id`, `role`, `parts` (JSON), `model`, `provider`, `model_name` (display name, added by migration `20261106000000`), `created_at`, `updated_at`, `finished_at`, and Prism columns (`prism_model_*`, `prism_hypercredit_savings`, `prism_dollar_savings`; Hyper only).
- Model: the newest assistant message's `model`, `provider`, `model_name` for the session. Messages written before 2026-11 have no `model_name`.
- Context used: `prompt_tokens + completion_tokens`. `updateSessionTokenCounters` **replaces** the values each step (not an accumulation): `completion_tokens` is the last output tokens and `prompt_tokens` is `contextTokens(usage)`, the prompt size the provider processed. The agent itself uses `CompletionTokens + PromptTokens` against the context window for auto-summarise (`agent.go` ~line 1293). After a summary, `prompt_tokens` is reset to 0.
- Context size: not in the DB. The agent reads `CatwalkCfg.ContextWindow` of the large model. The source is the Catwalk provider list (cached in `GlobalCacheDir`; file name unverified) or the user's config. A reader needs its own table or to parse that cache.
- Usage: `sessions.cost` accumulates (`session.Cost += cost`), zero for flat-rate models and for estimated usage. Token columns are the *current context*, not a running total of tokens spent.

**When written**: `sessions.Save` runs in the per-step finish callback (`agent.go` ~lines 1266-1281), so after every model step inside a turn, not only at turn end. WAL commits are visible to other connections as soon as they commit. A second process can open the DB read-only (`mode=ro`); readers need access to the `-shm` file, or use `immutable=1` (stale reads, not recommended). The data-dir lock applies only to server-mode workspaces (`WithDataDirLock`, off by default). **Not observed.**

**Matching**: the DB is per project, so cwd gives the file. Within it, the session is the row with the newest `updated_at` (`GetLastSession` uses this order), which is wrong when two TUIs run in one project. Exact match: launch with `-s <id>`, or take `crush session list --json` (the id is not a file name). No pid appears in the DB. In `crush server` mode several clients share one workspace by cwd (`docs/advanced/01-sessions.md`), with `IsBusy` and `AttachedClients` exposed through the server API, not the DB.

## Cross-harness answer for the recogniser decision

- A "live" read-only source exists for **Crush** (all of model, context used, usage; size from a table) and **Kimi** (model, usage, a probable context-used; size from `config.toml`). Both are by-design durable stores written per step or per record.
- **Aider** is live only as parsed Markdown, with model and per-message tokens and cost, but with no context numbers and no session identity. By the owner's rule (real-time source or mark and name only), Aider qualifies for model and cost, not for context.
- Context size is missing from all three. A recogniser that shows "used / size" must carry its own per-model window table, or read configs (Kimi `config.toml`, Crush's Catwalk cache), which may sit near credentials.

## Unverified and not found

- Nothing was run or observed: no harness is installed here, so write latency, the real on-disk shape of `wire.jsonl` lines, and the Windows paths are from source and docs only.
- Kimi: the slug rule for `wd_<slug>_<sha12>`; whether `token_counting.*` is the context figure; whether any wire or state record holds the context window size; `.lock` file contents beyond the payload fields seen; the 2.9.0 wire shape vs 2.3.1 (the earlier note's version).
- Aider: whether analytics-log events are written when analytics were never opted in (code suggests yes); behaviour with `--no-pretty` or quiet flags on announcement lines.
- Crush: the estimated-usage column name; the Catwalk cache file name; behaviour reading a live WAL DB on Windows with `mode=ro` (documented SQLite behaviour, not tested here).
- Searched: GitHub trees and file contents of the three repos via `gh api`; `docs/en/configuration/data-locations.md` and `providers.md` in kimi-code; the three repos' source files named above; this PC's `PATH` and home folder for `kimi`, `aider`, `crush`.

## Sources

- https://github.com/MoonshotAI/kimi-code : `docs/en/configuration/data-locations.md`, `docs/en/configuration/providers.md`, `packages/agent-core-v2/docs/wire-manifest.d.ts`, `packages/agent-core-v2/src/session/sessionMetadata/sessionMetadata.ts`, `packages/agent-core-v2/src/persistence/backends/node-fs/sessionLockService.ts`, `packages/core/src/store/append-log.ts`, `packages/core/src/llm/usage.ts`, `packages/core/src/llm/context-usage.ts`, `.changeset/journal-turn-ended-commit-boundary.md`
- https://github.com/Aider-AI/aider : `aider/io.py`, `aider/coders/base_coder.py`, `aider/args.py`, `aider/main.py`, `aider/analytics.py`
- https://github.com/charmbracelet/crush : `internal/db/migrations/`, `internal/db/connect.go`, `internal/db/sql/sessions.sql`, `internal/agent/agent.go`, `internal/config/load.go`, `docs/advanced/01-sessions.md`
