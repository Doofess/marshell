# A Claude Code mod without an install (issue #379)

Date: 2026-12-07. Claude Code read: **2.1.337** on this PC (`claude --version`). Local builds 2.1.335 and 2.1.336 sit beside it in `~/.local/share/claude/versions/`. Docs read from code.claude.com on 2026-12-07 (pages named per finding). The mods type declarations are read from GitHub `anthropics/claude-code` main, not from 2.1.337, see Q4.

Tags: **this PC** = observed here with the version; **documented** = a URL; **read** = read from the 2.1.337 binary's strings; **not found** = what was searched.

## The question

The owner ruled that a Marshell-managed Claude Code mod sends Claude Code's status data to Marshell's local API over HTTP, replacing the status-line bridge. If Marshell is installed on a PC where Claude Code was never installed, can it pre-install the mod? If not, the Doctor must catch the missing mod and say which data Marshell can't read without it.

## Answer first

1. **Nothing has to be installed.** A mod loads per launch from a folder Marshell owns, through `--plugin-dir <folder>`. It needs no `~/.claude`, no marketplace and no settings write. It adds to the user's own plugins and to any other `--plugin-dir`. It is not carried over by `--continue` / `--resume`: the flag goes on each launch, which Marshell builds anyway.
2. **The catch is a typed `claude`.** Marshell's tabs are shells, and the user can type `claude` in one. Then the only no-write route is the env var `CLAUDE_CODE_PLUGIN_DIRS` in the tab's environment, and **on this PC it loses** to the user's own `env.CLAUDE_CODE_PLUGIN_DIRS` in `~/.claude/settings.json` (probe, Q1). To cover a typed `claude` for sure, a write to `~/.claude/settings.json` through the config service is needed (`enabledPlugins` with a directory marketplace, untested for the first session; or an `env` merge).
3. **Three things can stop the mod, and Marshell can see only some of them in advance** (Q3): an old build (below 2.1.287 there are no mods), a managed `disableSideloadFlags` (Claude then **exits 1 at startup** when given `--plugin-dir`), and a managed `allowManagedModsOnly` (the mod is silently left out). A heartbeat from the mod is the one check that catches all three; the Doctor can also read the managed sources and `claude --version` before a launch.
4. **What the Doctor must name** (Q4): context ring and context percent, the 5-hour and 7-day plan limits (the footer plan ring), the model and effort shown in the status bar, and the session routing fields the compact-window recompute uses. Cost and token totals are not fed from the status line today.

## Q1. Loading a mod per launch, with no install

**`--plugin-dir` loads a mod.**
- Documented: [cli-reference](https://code.claude.com/docs/en/plugins/cli-reference.md#flags-that-load-a-plugin-for-one-session): "Load a plugin from a directory or `.zip` archive ... Each flag takes one path", repeatable; the plugin is session-only, id `<name>@inline`.
- This PC (2.1.337): `claude plugin validate <probe-a>` on a scratch plugin whose `hooks/hooks.json` holds `{"modules":["./register.js"]}` printed `./register.js hooks: session.measure`, `calls: $.http.fetch`, `Hosts: 127.0.0.1:9`, and exited 0 for probe-b. `claude --plugin-dir <probe-a> plugin list --json` listed `probe-a@inline`, `scope: session`, `enabled: true`.
- The owner's wiki records the same for a probe mod in October 2026 (`claude-setup/session-cards-mod.md`: "start it with `claude.exe --plugin-dir <probe mod folder>`"). That run was an interactive session; mine were `plugin list` runs, which show the plugin as found and enabled, not the hooks module running.

**Trust prompt or one-time approval.**
- Documented ([mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md#know-which-controls-still-apply)): "Trust prompts come first. In an interactive session in a directory the user hasn't trusted yet, no mod loads until they answer the trust prompt." Troubleshoot ([mods troubleshoot](https://code.claude.com/docs/en/plugins/mods/troubleshoot.md#no-mod-loads-in-a-directory-you-opened-for-the-first-time)): "No mod loads in a directory you opened for the first time ... accept the trust prompt". So a mod does not run in a folder the user has not yet trusted, whatever the flag. That is the workspace trust dialog, not a prompt about the mod.
- Documented: no separate approval for `--plugin-dir` is described on the cli-reference, create or loading pages. The one-time question in the wiki (dev-mods hot load: "makes the engine ask the user once") belongs to the hot-load folder `~/.claude/dev-mods/`, a different route.
- Not tested: an interactive first launch (the brief forbids starting a session). Marshell's own first-run in a fresh folder therefore shows Claude's trust dialog before the mod's first heartbeat. The Doctor must not call that "mod missing".

**Several `--plugin-dir`s, and `CLAUDE_CODE_PLUGIN_DIRS`, combine without replacing the user's plugins.**
- Documented ([create plugin](https://code.claude.com/docs/en/plugins/create.md#load-plugins-from-an-environment-variable)): the variable's plugins "load in addition to any you pass with `--plugin-dir`"; separator `;` on Windows, `:` on Unix, absolute paths or `~`, relative paths skipped; needs 2.1.280 or later ([env-vars](https://code.claude.com/docs/en/env-vars.md)). Same-name rule ([loading](https://code.claude.com/docs/en/plugins/loading.md#name-conflicts)): a session-only plugin replaces an installed one of the same manifest name, so the mod's manifest name must be unique to Marshell.
- This PC, 2.1.337, `plugin list --json`:
  - `claude --plugin-dir probe-a --plugin-dir probe-b plugin list` gave `probe-a@inline`, `probe-b@inline` and `session-cards@inline` (the user's own, from settings) plus the installed `mattpocock-skills`, `frontend-design`, `logo-design`, the `skills-dir` ones and the built-ins. Nothing was replaced.
  - **The env var lost to the user's settings.** `CLAUDE_CODE_PLUGIN_DIRS=<probe-a> claude plugin list` listed only `session-cards@inline`. This PC's `~/.claude/settings.json` sets `env.CLAUDE_CODE_PLUGIN_DIRS` to `C:/dev/claude-setup/mods/session-cards` (line 5), and the settings value replaced the process value.
  - **With the user settings source off it won.** `CLAUDE_CODE_PLUGIN_DIRS=<probe-a> claude --setting-sources project plugin list` listed `probe-a@inline`.
  - **On a machine with no user settings it works.** With `CLAUDE_CONFIG_DIR=<empty scratch folder>`: `CLAUDE_CODE_PLUGIN_DIRS="<probe-a>;<probe-b>"` listed both. This is the nearest read-only stand-in for "Claude Code newly installed, no `~/.claude`". Claude wrote `.claude.json` and `backups/` into that scratch folder while running `plugin list`.
  - The flag and the settings-env value together both load (first bullet). So the flag is additive and safe; the env var is only safe where the user's settings leave it unset.
- Caveat: these were `plugin list` runs, not sessions. Whether a session reads settings `env` the same way is documented only by the loading page's remark that [project and local settings can't set this variable](https://code.claude.com/docs/en/settings-reference.md#variables-claude-code-ignores-in-env).

**`--continue` / `--resume`.**
- Documented: plugin loading is a launch property; the flag docs describe "this session only" and no page says the plugin set is stored in a conversation. `/bg` is documented to preserve `--plugin-dir` for backgrounded sessions (CHANGELOG, `/bg` entry), which shows the flag is a launch argument.
- Read: `resume_args` in `crates/core/src/profiles/detect.rs` builds `--resume <id>`, `--resume <id> --fork-session` and `--continue`. The `--plugin-dir` argument must be added to those launches too.
- Wiki: the October 2026 resumed-transcript probe loaded a logging mod; it was given the flag on that launch.
- Not tested: an interactive `--resume` (no sessions started). The state a mod saves with `$.state.set(..., { lasts: "transcript" })` is restored on resume and fork (CHANGELOG 2.1.333), but a mod that sends everything on each event needs none.

**Who builds the command line.** Marshell spawns a shell or an agent profile in a ConPTY (`crates/core/src/server/sessions.rs`, `spawn_into_map`: env `MARSHELL_TAB_ID`, `MARSHELL_AGENT` and the rest are set per tab). A launch from the Marshell launcher has an argv Marshell builds (`profiles/detect.rs`), so it can carry `--plugin-dir`. A `claude` the user types into a pwsh tab is not built by Marshell; it only inherits the tab's env. Today's hooks and the `statusLine` bridge sit in `~/.claude/settings.json` and cover both.

## Q2. Install-time options

Marshell's hook plan already creates a missing `~/.claude/settings.json` (`crates/core/src/agents/claude/hooks.rs`, test `install_creates_a_missing_settings_file`), through the config service. So creating the settings file before Claude exists is an accepted write, not a new kind. Whether a pre-existing `settings.json` changes Claude's first-run onboarding is **not found** (no first-run on this PC; I did not install anything).

| Route | Writes | Typed `claude` | Fresh machine | Notes |
|---|---|---|---|---|
| A. `--plugin-dir <Marshell folder>` on launches Marshell builds | nothing | no | yes | The folder is Marshell's own (`~/.marshell/...`). Additive. Fails with exit 1 if `disableSideloadFlags` is managed. |
| B. `CLAUDE_CODE_PLUGIN_DIRS` in the tab env | nothing | yes | yes | Loses to a user `env.CLAUDE_CODE_PLUGIN_DIRS` (this PC). A managed `disableSideloadFlags` rejects it too (documented, "folders named in the variable"); whether that exits or skips is not tested. |
| C. User settings `extraKnownMarketplaces` (`directory` source) plus `enabledPlugins` | `~/.claude/settings.json` through the config service | yes | yes, once settings exist | Documented ([loading](https://code.claude.com/docs/en/plugins/loading.md#enabled-in-project-settings-but-not-installed)): a plugin listed by relative path in a marketplace added from a local path "loads at session start" with nothing to run. A marketplace settings declare but the user lacks on disk is cloned in the background after start, then plugins reload. First-session timing **not tested**: it writes `~/.claude/plugins/known_marketplaces.json`, which the brief forbids. Plugin stays on if the user later deletes `~/.marshell`: Claude shows an error row. |
| D. A skills-dir plugin at `~/.claude/skills/<name>/` | a folder in Claude's tree (`claude plugin init` makes one) | yes | needs `~/.claude` | Documented ([loading](https://code.claude.com/docs/en/plugins/loading.md#skills-directory-plugins-blocked-by-managed-settings)): skipped without any message when an admin sets `strictPluginOnlyCustomization` or an allowlist with no `skills-dir`. The `dev-mods` hot-load folder is another folder in the same tree. |
| E. Managed settings (HKLM `SOFTWARE\Policies\ClaudeCode` value `Settings`, or `C:\Program Files\ClaudeCode\managed-settings.json`) | needs admin rights | yes | yes | Ruled out ([managed-settings](https://code.claude.com/docs/en/managed-settings.md)). Managed settings rank above every user setting, which makes the mod the organisation's, and "the machine has managed settings" makes the built-in guard load ([mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md#know-what-happens-by-default)). Whether an HKCU value counts as "managed settings" for the guard: **not found**. |

AGENTS.md: "Never silently edit a user's CLI configuration" and "Follow the planned config service, preview, backup, atomic-write, managed-file, and undo rules". Routes A and B write nothing. C and D write and so go through the config service with a preview and an undo. A mod folder under `~/.marshell/` is Marshell's own home, so placing the files there is not a harness config write.

## Q3. Failure cases and what Marshell can detect

**An organisation's mod policy** (all documented, [mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md) and [troubleshoot](https://code.claude.com/docs/en/plugins/mods/troubleshoot.md)):
- `allowManagedModsOnly` (the built-in guard's option): mods from `--plugin-dir` or the user's plugins are refused; the debug log and, in a hot-reloading `--plugin-dir` session, the transcript carry `mods are limited to your organization's by policy (allowManagedModsOnly)`. The guard loads when the machine has managed settings or `managed-mcp.json`, or the session runs on a Team or Enterprise `/login`.
- `disableSideloadFlags`: `--plugin-dir` and `--plugin-url` are rejected: "Claude Code then prints that the flag is disabled by your organization's managed settings and exits `1` without starting" ([cli-reference](https://code.claude.com/docs/en/plugins/cli-reference.md#flags-that-load-a-plugin-for-one-session)). So a blind `--plugin-dir` can **stop a session from starting**. Before launching, read the managed sources, read-only: HKLM `SOFTWARE\Policies\ClaudeCode` `Settings`, `C:\Program Files\ClaudeCode\managed-settings.json` and `managed-settings.d\` ([managed-settings](https://code.claude.com/docs/en/managed-settings.md#where-each-mechanism-stores-the-policy)); server-managed settings cannot be read from disk. My `--settings` probe with `{"disableSideloadFlags":true}` did not block the flag, as documented ("Claude Code ignores ... other settings files"); it ran through `plugin list`, so it says nothing about session start.
- `disableAllHooks` (managed) and `allowManagedHooksOnly`: the mod is left out; log line `hooks module <id> not loaded: disableAllHooks in managed settings` / `only managed plugins and built-in plugins run`.
- Network policy: if the organisation's policy disallows WebFetch, "Claude Code also refuses every mod's `$.http.fetch` request"; `CLAUDE_CODE_DISABLE_WEB_FETCH` and a `WebFetch` deny rule do **not** stop a mod's fetch; `CLAUDE_CODE_DISABLE_NONESSENTIAL_TRAFFIC` stops mods' fetch only before 2.1.288 ([mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md#know-which-controls-still-apply)). Nothing documented restricts `127.0.0.1`.
- A remote "rollout switch" can turn installed mods off (`hooks modules are turned off for installed plugins in this process: the rollout switch served off`). `--plugin-dir` mods are not named as exempt; whether they are is **not found**.
- The hooks worker: if it crashes three times, "Claude Code unloaded every mod that isn't built in", reported as `hooks: mods that run in the hooks worker are off for this session`.

**An older Claude Code.**
- Documented: mods are on by default from **2.1.287** in the terminal (2.1.286 in the Desktop app), "In the terminal, use Claude Code v2.1.287 or later" ([mods overview](https://code.claude.com/docs/en/plugins/mods/overview.md#turn-mods-on-or-off)). CHANGELOG 2.1.287: "Added Claude Mods: plugins may now modify deeper behavior". `CLAUDE_CODE_PLUGIN_DIRS`: 2.1.280.
- `$.http.fetch`: its first appearance is **not found**. The earliest CHANGELOG entries for it are the fixes in 2.1.296 and 2.1.299; [mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md#know-which-controls-still-apply) says "Before v2.1.288, the variable stopped every mod's `$.http.fetch` request", so it exists in 2.1.287 and 2.1.288. I searched the CHANGELOG (raw GitHub copy) for `http.fetch`, `$.http`, `FUNCTION_HOOKS`, `session.measure`, `session.usage`. `$.process.open` is 2.1.336 (CHANGELOG), which the chosen HTTP route does not need.
- `session.measure`: first version **not found** (only its `promptCache` field, 2.1.333, and `$.session.usage()` cost counting, 2.1.325, are mentioned). The string `session.measure` is in the binaries of 2.1.335, 2.1.336 and 2.1.337 here. Practical floor to promise: 2.1.335; nothing older was available to test.
- Marshell can read this before any launch: `claude --version`. A build older than the floor means "mod can't run".

**A mod that fails to load, and the channels that show it.**

| Channel | Sees | Misses |
|---|---|---|
| Preflight `claude --plugin-dir <mod> plugin list --json` (this PC) | the plugin was found, enabled, `installPath` | the hooks module (it showed `probe-a` with no check of `register.js`) |
| `claude plugin validate <mod>` (this PC) | hooks, calls, env reads, fetch hosts; exit 0 | run time. A fetch URL built from a file is accepted: probe-b printed `Hosts not read for: modules (1)` and exit 0. So a dynamic loopback port is allowed at validate. |
| `claude plugin test` in a folder with no mod (this PC) | prints `no hooks module to load` when mods can load; documented to print `hooks modules are turned off here` for `disableAllHooks` or policy, and the rollout-switch lines | `allowManagedModsOnly` (documented: "which this command doesn't report") |
| **Heartbeat** from the mod (`session.start`, then the first `session.measure`) compared with Marshell's own SessionStart hook event for the same tab | every cause: version, policy, a load error, a missing trust answer | cannot tell the cause apart; and `session.measure` waits for the first turn to end (d.ts: fires "after each main-thread turn, and when a rate-limit window moves a whole point"), so only a `session.start` post marks "loaded" at startup |
| Transcript JSONL | a dim line in a session that hot-reloads a plugin directory, i.e. an interactive `--plugin-dir` session (documented); wiki: `<mod>: This mod reloaded…` / `…didn't load` | any session without `--plugin-dir` (an installed mod writes only to the debug log); the text is not a stable contract |
| `--debug-file` log | `hooks module <id> loaded (worker, ...tier user); events: ...`, `... not loaded: <reason>`, `refused by cc-plugin-sec-default` | needs Marshell to pass `--debug-file`; the debug log can hold other session data. Not recommended as a normal channel. |
| `system/init` `plugin_errors` in `claude -p --output-format stream-json` (documented, CHANGELOG 2.1.283 `path` entry) | load failures of `--plugin-dir` | interactive sessions |

Detection caveat: `SessionStart` for a mod can fire before the mod has loaded; CHANGELOG 2.1.334: "a plugin's SessionStart hook being skipped in terminal and background sessions when the plugin finished loading after the session started; a mod on that event can now hear it twice". Give the heartbeat a grace period (and count a first `session.measure` as loaded), and accept a second `session.start`.

## Q4. The data at stake

### What Marshell reads through the bridge today

The bridge (`crates/hook/src/statusline.rs`) forwards the status line's stdin body to `POST` on the core; `fold_statusline_with_window` (`crates/core/src/agents/claude/status.rs`, called from `crates/core/src/server/hook.rs` around line 625) reads these keys:

| Status-line key | Marshell field | Feeds |
|---|---|---|
| `model.display_name`, else `model.id` | `LiveStatus.model` | the status bar's model item (`stripItems.ts`, id `model`, never dropped) and the row |
| `effort.level` | `LiveStatus.effort` | the "· high" detail on the model item |
| `context_window.used_percentage` | `context_pct` | the context ring, the `ctx` meter in the strip (never dropped), the departures board (`board.ts` `ctxText`), the sidebar |
| `context_window.total_input_tokens` with `context_window.context_window_size` | recomputes `context_pct` against the user's compact window, capped by the model window | the same ring and meter. The window comes from the settings files via `workspace.project_dir` or `cwd`. |
| `workspace.project_dir`, else `cwd` | not stored | picks which settings files give the compact window |
| `session_id` | session routing (`HookRole::Statusline` -> `text("session_id")`, `hook.rs` line 342) | binds the post to the row |
| `rate_limits.five_hour.used_percentage`, `.resets_at` | `five_hour_pct`, `five_hour_resets_at` | the footer plan ring (`planRing` in `toRow.ts`: highest unreset window across Claude tabs) and the `5h` strip item |
| `rate_limits.seven_day.used_percentage` | `seven_day_pct` | the `7d` strip item (droppable). `seven_day.resets_at` is not read. |

The Doctor also checks "Your status line isn't chained through Marshell any more" (`doctor/checks.rs`, a `HookInstall::Partial` sentence). The bridge also keeps the user's own `statusLine` running, which a mod makes unnecessary.

**Not fed by the status line:** cost (`stripItems.ts` shows `cost` only when `row.usage.costUsd` is known), token in/out and `inContext`. I searched `crates/` and `src/` for `cost_usd` and `costUsd`: only UI types, fixtures and the formatter match, and `crates/core/src/agents/claude/usage.rs` reads MCP tool and skill use from transcripts. So the Doctor must not list cost as lost; the mod could newly supply it.

### What the mod can read in `session.measure` and `$.session.*` (documented, GitHub main d.ts)

Source: `https://raw.githubusercontent.com/anthropics/claude-code/main/mods/types/claude-code.d.ts`, read 2026-12-07. **Not from 2.1.337**: no generated copy of the type declarations exists on this PC and the type names are not strings in the binary, so I could not diff the d.ts against the installed build. What the 2.1.337 binary confirms (read): `session.measure` is in the engine's event list; the context figures are built by the same function as the status line (`total_input_tokens`, `context_window_size`, `used_percentage`); the rate-limit rows are built as `{kind, percentUsed, resetsAt: <ISO string>}` for `five_hour`, `seven_day` and a gateway `spend_limit`.

- `session.measure` input: `{ context: { tokens?, window, percent? }, rateLimits: [{ kind, percentUsed, resetsAt? }], cost?: { usd, hasUnknownPrice? }, promptCache?, changed: [...] }`. It is "pushed, not polled", fires "after each main-thread turn, and when a rate-limit window moves a whole point". `$.session.usage()` returns the same plus `startedAt`.
- Gaps against what Marshell reads:
  - **Cadence:** the status line refreshes inside a turn; `session.measure` fires at a turn's end and on a limit point change. The context ring would update less often during a long turn (status-line cadence not re-read here).
  - **Percent when the window is empty:** the binary returns only `{window}` when `total_input_tokens` is 0, so `percent` is absent then, as the bridge's `used_percentage` is null.
  - **Reset time:** an ISO string, not Unix seconds. `planRing` compares seconds, so the core needs a conversion. The seven-day reset is there too, unused today.
  - **Model:** `$.session.model()` gives the id; no `display_name` was found. Marshell already falls back to `model.id`.
  - **Effort:** not on `session.measure`. The d.ts has it on settings-hook input (`classic.*` events: "Same shape as StatusLineCommandInput.effort", present for hooks that fire in a tool-use context). Where the built-in guard loads (a Team or Enterprise login, or managed settings), a user's mod's hooks on `classic.<Event>` "never run" ([mods admin](https://code.claude.com/docs/en/plugins/mods/admin.md#know-which-hooks-of-a-users-mod-dont-run)). So effort may be unavailable under an organisation's guard. Effort is **not found** on any other mod surface I searched (`effort:` entries in the d.ts: turn, model-call and agent shapes only).
  - **Session id and cwd:** `$.session.id()`, `$.session.cwd()` exist (d.ts); `project_dir` as such was not found, and the core uses it for the compact window.
  - **Which tab:** the mod can read `MARSHELL_TAB_ID` with `$.env.get` (validate printed `env reads: MARSHELL_HOME, MARSHELL_TAB_ID` for probe-b) and the endpoint with `$.fs.read` of `<home>/run/endpoint.json`. The token lives in that file the hook already reads (`crates/hook/src/endpoint.rs`).
  - **Cost** is new: `cost.usd`, an estimate that Claude Code asks mods to label as one.
  - **A `StatusLine` render site exists** (d.ts, terminal only) and fires whether or not the user has a `statusLine`, but it only draws; it carries the command's output text, not the figures.
- Tier: a mod loaded by the user counts as a "user's" mod. On Team or Enterprise logins, or any machine with managed settings, the guard also passes over `telemetry.log`, `session.compact`, `settings.read` and the `classic.*` events for user mods; `session.measure` and `session.start` are not on the documented list.

### What the Doctor names when the mod is missing (or its channel is down)

A short list per cause:
- Mod not running (any cause above): "Marshell can't read context use, the 5-hour and 7-day plan limits, or the model and effort of Claude Code sessions. The status bar's model, context and limit items, the context ring and the plan ring stay empty. Session state (working, needs permission, done) is not affected: it comes from hooks."
- Mod running but `classic.*` blocked by a guard: "effort can't be read".
- Not lost: cost and token totals (never read today).

## Options, ranked for the owner

1. **A and B together, then C as the fix the Doctor offers.** Marshell-built launches carry `--plugin-dir` (no write, additive, resume-proof because added per launch). Tabs set `CLAUDE_CODE_PLUGIN_DIRS` for a typed `claude` where the user's settings leave it unset. The Doctor reports "mod not loading in this tab" from the heartbeat and offers C (a directory marketplace plus `enabledPlugins`, written through the config service with preview and undo) for a typed `claude` that B loses to. Reads the managed sources and `claude --version` before adding the flag so a session never fails to start.
2. **C alone.** One config-service write, covers every launch and a typed `claude`, creates `settings.json` the way the hooks plan does. First-session timing and the first-run onboarding effect are not tested; needs a real Claude Code first run on a fresh machine to prove.
3. **D (skills-dir plugin).** Loads with no flag, but writes inside `~/.claude/skills/`, silently skipped under common policies.
4. **Not recommended: E (managed settings)**: needs admin, outranks the user's settings, and may load the guard.

The brief's answer to "can Marshell pre-install the mod when Claude was never installed": yes in the sense that no pre-install is needed for routes A and B; no for any route that lives in Claude's own tree, and C is the only one that works for a typed `claude` before Claude exists, because a missing `~/.claude/settings.json` is created by the same config-service write.

## Changes to earlier notes

No earlier note is contradicted. `2026-10-19-claude-live-status-live-check.md` finding 1 ("No status line reached the core when the person has none of their own") disappears as a case with the mod route. I read that note's status-line lines and searched the other three Claude notes (`2026-10-19-claude-hooks-install-live-check`, `2026-10-23-claude-code-setup`, `2026-10-23-claude-transcripts`) for `status line` / `statusLine`: no claim to replace. The wiki's "`--plugin-dir` loaded a probe mod in October 2026" is confirmed here for 2.1.337 as a `plugin list` result only.

## What stays unknown

- First interactive launch with `--plugin-dir`: the trust dialog, and the first run after the first `session.start`.
- Route C in a first session, and Claude's first-run behaviour with a pre-existing `settings.json`.
- `session.measure` and `$.http.fetch` first versions; the 2.1.337 type declarations (only GitHub main read).
- Whether the env var exits or is skipped under `disableSideloadFlags`; whether `--plugin-dir` mods are exempt from the remote rollout switch; whether an HKCU policy value loads the guard.
- Side effects of my probes on the real config dir: the `plugin list`, `plugin validate` and `plugin test` commands ran against the real `~/.claude`; a fresh config folder showed Claude writes `.claude.json` and `backups/`, so the real one may have been touched. I did not diff it. The probe plugins and the fresh config folder are in `%TEMP%\marshell-scout\mod\`.

## Probe files and method

- The notes guard allowed only `%TEMP%\marshell-scout\mod\` for written probe files (not the brief's scratchpad path). The CHANGELOG and d.ts downloads (curl) went to the brief's scratchpad `...\scratchpad\marshell-scout\mod\`.
- No session was started; no `claude -p`; `~/.claude/settings.json` was read only for the keys `PLUGIN_DIRS`, `enabledPlugins` and `statusLine` (grep with line numbers); no credentials were read.
