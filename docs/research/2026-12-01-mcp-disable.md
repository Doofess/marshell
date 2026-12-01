# Keeping `.mcp.json` servers out of a bypass-mode main session (2026-12-01)

Question: with `bypassPermissions` plus `skipDangerousModePermissionPrompt`, does `disabledMcpjsonServers` in project `.claude/settings.json` keep the three `.mcp.json` servers out of the main session, and do roster agents' inline `mcpServers` still start? What do Copilot CLI and Qwen Code do with the same files? What else works?

Evidence kinds: **this PC** (binary read, Claude Code 2.1.333, `C:\Users\Home Office\.local\bin\claude.exe`, build 2026-11-30) or **documented** (URL). Nothing was run in a Claude session; no setting was changed.

## Answer

1. **Yes.** The disabled list is checked first and returns "rejected" before any automatic approval is tried. A rejected `.mcp.json` server is not loaded, in any permission mode. The setup-review claim (bypass plus the skip flag approves pending servers) is true for servers that are still pending, and the fix works because a disabled name never reaches that step.
2. **Yes, for inline definitions.** An inline `mcpServers` entry (a key with a config object) is built as an agent-scope server and never consults `disabledMcpjsonServers`. A bare **string** entry (`- context7`) resolves through the project's approved servers, so it would fail for a disabled name. All eight roster agents use inline entries, so they are unaffected.
3. **Neither reads it.** Copilot CLI 1.0.106 and Qwen Code 0.26.5 have no `disabledMcpjsonServers` or `enabledMcpjsonServers` anywhere in their code. Copilot's own switch is `disabledMcpServers`; Qwen's are `mcp.excluded` and its own approval file. Neither takes an MCP key from `.claude/settings.json` (Qwen reads it only in an explicit import command).
4. Other ways: `--strict-mcp-config` at launch, removing the servers from `.mcp.json`, or a managed policy. Details and trade-offs below. The settings-file list is the only one that is committed, per-project and survives bypass.

## 1. Order of decision (this PC, 2.1.333, read from the binary)

The approval function, as minified (names are the binary's):

```
function igt(e){ let n=hr();                       // merged settings
  if(n?.disabledMcpjsonServers?.some(r=>cro(r,e))) return "rejected";   // 1st
  if(!yg()) return kBo(e)?"approved":"pending";    // approved by enableAll / enabledMcpjsonServers
  if(n?.enabledMcpjsonServers?.some(...)||n?.enableAllProjectMcpServers) return "approved";
  return "pending" }
function vqt(e){ let n=igt(e);
  if(n!=="pending") return n==="approved"?{status:n,by:"settings"}:{status:n};   // rejected stops here
  if(wE()) return {status:"pending"};
  if(TMe() && jrn() && Yt("projectSettings")) return {status:"approved",by:"bypass"};   // bypass auto-approval
  if(ye() && Yt("projectSettings")) return {status:"approved",by:"non_interactive"};
  return {status:"pending"} }
```

- `TMe()` is "this session was started in bypass mode"; `jrn()` is `skipDangerousModePermissionPrompt` true in **policy or user** settings (not project). Both hold on this PC: `~/.claude/settings.json` has `"defaultMode": "bypassPermissions"` and `"skipDangerousModePermissionPrompt": true`.
- So the order is: disabled list, then explicit approval (`enabledMcpjsonServers`, `enableAllProjectMcpServers`), then the bypass and non-interactive auto-approval, else pending. The bypass branch only runs for a server that came back "pending".
- A project-scope server loads only when its status is "approved": `cBo` returns `"project-approval"` (not loaded) for any other status when the server's scope is in `["enterprise","managed","local","user","project"]`; `sDr`/`zM` apply the same test.
- The list merges across sources: `hr()` is the merged view, and the schema text is "List of rejected MCP servers from .mcp.json". `disabledMcpjsonServers` is also in the engine's list of keys that policy settings can carry, so a managed source can force it.
- **Documented** (https://code.claude.com/docs/en/mcp): "Claude Code also skips the prompt in a session you start in `bypassPermissions` mode with `skipDangerousModePermissionPrompt` set in your user settings or in managed settings. To keep a server out anyway: Add it to `disabledMcpjsonServers`, which blocks it in every permission mode." And "A `disabledMcpjsonServers` entry in any settings file still rejects the server." `claude mcp get <name>` shows `Rejected (see disabledMcpjsonServers in settings)` (the binary has the same string).
- Supports the 2.1.332 fact in `claude-code-engine-facts.md` ("`.mcp.json` approval ... `enabledMcpjsonServers`"): this adds the reverse key and the order. No earlier note is contradicted. `2026-11-06-mcp-and-skills.md` line 30 already says a `.mcp.json` server is turned off with `disabledMcpjsonServers`; it didn't cover bypass.
- Not covered by the binary read: whether the `hr()` merged view ignores the project file when the folder is untrusted. The docs say only approvals (`enabled...`, `enableAll...`) from the project file wait for trust; a disabled entry is a restriction. Check it in the acceptance probe.

## 2. Agent frontmatter `mcpServers` (this PC, 2.1.333, read from the binary)

- Inline entry: `bp()` returns `{name, config:{...spec, scope:"agent", agentSource}, isNewlyCreated:true}`. `Ua()` then checks managed MCP policy and `gp(name, config)`; its only refusal is `"project-approval"`, which `cBo` returns only for the scopes above. `"agent"` isn't one of them, so a same-named entry in `disabledMcpjsonServers` has no effect. The agent connects its own client with `connectToServer`.
- String entry: `bp()` calls `zM(name)`, which finds the server only if its `.mcp.json` status is approved. For a disabled name the log reads "MCP server not found: <name>" and nothing starts.
- Gates that do apply to inline servers: the agent file's folder must be trusted ("Skipping frontmatter MCP servers ... not trusted", already in the engine facts); `--strict-mcp-config` skips string specs only; reserved names (`gue()`) are skipped; managed policy can block.
- When the main thread is an agent (`agent` setting), its inline servers connect at startup beside `.mcp.json` servers (documented, https://code.claude.com/docs/en/sub-agents, "Scope MCP servers to a subagent"). Marshell's main session is not an agent file, so this doesn't arise.
- Permission rules are by tool name, not origin: `mcp__webview__new_page`, `close_page`, `select_page` in `permissions.deny` still apply to `live-checker`'s own `webview` server. That is existing behaviour; noted because the names stay the same.
- This is read, not run. The engine facts line "frontmatter `mcpServers` with inline config started a server for that agent only" (2.1.332) covers the start; the combination with a disabled list is untested. Proposed check below.

## 3. Other CLIs

### Copilot CLI 1.0.106 (this PC)
- Reads `.mcp.json` and `.github/mcp.json` from the working folder up to the repo root, and user `~/.copilot/mcp-config.json`; not `.vscode/mcp.json`. Documented: https://docs.github.com/en/copilot/how-tos/copilot-cli/customize-copilot/add-mcp-servers. In `cli-main.js` the lookup tests `.mcp.json` then `.github/mcp.json` per folder.
- `grep -c McpjsonServers` on `%LOCALAPPDATA%\copilot\pkg\win32-x64\1.0.106\cli-main.js`: 0. The binary has `disabledMcpServers` and `enabledMcpServers` (its own settings keys; `/mcp disable NAME`, `copilot mcp disable NAME`, documented on the page above).
- The `.claude/settings.json` keys it reads are the shared subset in `2026-11-06-copilot-cli.md` line 396 (`companyAnnouncements`, `disableAllHooks`, `enabledPlugins`, `extraKnownMarketplaces`, `hooks`). No MCP key. Not found in the binary either.
- Per that note line 395, `disabledMcpServers` is repo-overridable in `.github/copilot/settings.json` and unions across scopes. Whether a repo-level `disabledMcpServers` stops a server that comes from `.mcp.json` was not probed.
- So a Copilot session in this repo loads all three `.mcp.json` servers (the folder-trust prompt aside) whatever `.claude/settings.json` says.

### Qwen Code 0.26.5 (this PC, `%LOCALAPPDATA%\qwen-code\qwen-code\lib\chunks`)
- Reads `<cwd>/.mcp.json` (`loadProjectMcpServers`, scope `project`) and `.qwen/settings.json`. Project-scope servers are gated by `isGatedMcpScope` (`project`, `workspace`) against `~/.qwen/mcpApprovals.json` (`QWEN_CODE_MCP_APPROVALS_PATH` moves it): state is pending unless the record's config hash matches and says approved; a "rejected" record wins on a merge. In `yolo` approval mode the pending list is skipped (`approvalMode==="yolo"?void 0:getPendingGatedMcpServers(...)`), so servers are not asked about; whether they connect then was not traced.
- `McpjsonServers`: 0 hits across `cli.js`, `cli-entry.js` and every chunk. `.claude/settings.json` is read in one place: the explicit import code (`loadClaudeCodeMcpSources`, `getClaudeProjectSettings`), which copies its `mcpServers` and `~/.claude.json` ones into Qwen's settings on request. It does not read the approval keys.
- Qwen's off switch is `mcp.excluded` (globs, beats `mcp.allowed`), already in `2026-11-06-mcp-and-skills.md` line 145.
- Not found: Qwen docs page naming `.claude/settings.json` as a live source (searched bundled docs only by code, not read page by page).

Implication: if the three servers must be off in Copilot and Qwen too, each needs its own key (`disabledMcpServers` in `.github/copilot/settings.json`; `mcp.excluded` in `.qwen/settings.json`). `disabledMcpjsonServers` is Claude-only.

## 4. Other ways to keep `.mcp.json` servers out in bypass mode

| Way | Source | Effect in bypass | Trade-off |
|---|---|---|---|
| `disabledMcpjsonServers` in project `.claude/settings.json` | engine read; documented | Rejected before bypass approval | Committed, per project. Servers stay in `.mcp.json` for Copilot and Qwen. Names must match (`cro`: exact, or equal after name normalisation; not globs). Lists merge across files, so a local file can't remove an entry. |
| Same list in `~/.claude/settings.json` | docs | Same | Applies to every project on this PC; not shared. |
| Same list in `.claude/settings.local.json` | docs | Same | Per user, uncommitted; the fresh clone and the worktrees of other users get nothing. |
| `--strict-mcp-config` at launch | docs, https://code.claude.com/docs/en/mcp (v2.1.246+ for skipping the prompt) | Loads only `--mcp-config` servers; `.mcp.json` skipped | Must be on every launch line; Marshell's launcher would have to add it. String specs in agent files are skipped (`bp`), inline ones still start. |
| Delete the servers from `.mcp.json` (agents carry them inline) | engine read | Nothing to load | Loses Copilot's and Qwen's use of `.mcp.json`; no rejected-status audit trail; `webview` would then exist only inside `live-checker`. |
| `enableAllProjectMcpServers: false` / no `enabled...` list | engine read | **No effect**: unapproved is "pending", and bypass approves pending | This is the current state and why all three load. |
| `permissions.deny` on `mcp__<server>__*` | engine (`$i`) | Servers still connect and cost startup; tools refused | Doesn't save startup time or tokens (names and instructions still load). Not a fix. |
| Managed `allowedMcpServers` / `deniedMcpServers` / `managed-mcp.json` | docs (`managedMcpServers` v2.1.259+), engine | Hard block | Needs managed settings under `C:\Program Files\ClaudeCode\`, admin rights, applies to every project; the engine keeps `deniedMcpServers` and `allowManagedMcpServersOnly` as policy-only keys. Overkill here. |
| `disableClaudeAiConnectors: true` | already set | Only claude.ai connectors | Doesn't touch `.mcp.json`. |

## Proposed acceptance check (not run)

After the setting lands, in a **new interactive session started by the user** from the repo root (any mode):

1. `/mcp`: the three servers should not be listed as connected; `claude mcp get webview` (outside a session) should print `Rejected (see disabledMcpjsonServers in settings)`.
2. In the session, ask for the tool list: no `mcp__webview__*`, `mcp__context7__*` or `mcp__microsoft-learn__*` names.
3. Spawn `live-checker` (`webview`) and `scout` (`context7`, `microsoft-learn`) and have each call one MCP tool. Debug log should hold "Connected to MCP server 'webview' with N tools" for the agent, not "skipped: not approved for this project".
4. Repeat 1 and 2 from a clean untrusted copy of the folder to settle the trust question in section 1.

A version bump can change this: re-read `igt`/`vqt` after an update.

## Not found

- A Claude Code changelog line stating the order; the docs sentence and the binary agree, which is enough.
- Whether Qwen connects `.mcp.json` servers in `yolo` mode, and whether Copilot's `disabledMcpServers` covers `.mcp.json` servers: not probed.
- `claude mcp get --settings` isn't an option (`error: unknown option '--settings'`), so the rejected state couldn't be shown without editing settings.
