# Claude Code setup for Marshell (2026-11-28)

**Goal:** rebuild the Claude Code tool set for this repo after the clean slate (PR #229): plugins, MCP servers, language servers, hooks, skills, agents and `CLAUDE.md`. Everything applies to Marshell only. Nothing in `~/.claude/` or `Doofess/claude-setup` changes, apart from this checkout's untracked `.claude/settings.local.json`.

**Branch:** `claude-tooling`, cut from `origin/main` at `f24b6d98`, worktree `.claude/worktrees/claude-tooling`.

**Claude Code version:** 2.1.332. Every setting below was checked against its binary or its docs from 2026-11-28.

## Decisions (2026-11-28)

The user answered these through AskUserQuestion.

1. **Webview driver:** Chrome DevTools MCP, which replaces the removed Playwright `webview` server. Playwright MCP 0.0.86 is the fallback if Chrome DevTools MCP can't attach to WebView2.
2. **Slice workflow:** Superpowers again, for Marshell only, plus a `worker` agent (Sonnet) and the `marshell-reviewer` agent (Opus).
3. **Language servers:** rust-analyzer always on. TypeScript 7's own server (the typescript-native-lsp plugin) goes in only if a probe shows clean diagnostics; otherwise there is no TypeScript server.
   - The user asked about this one twice.
   - The data behind the answer, 2026-11-09 to 2026-11-28: rust-analyzer's 1,283 pushed diagnostics were real compile errors (699 errors).
   - In the same period, TS 6.0.3's 5,878 were mostly worktree noise: 2,187 "Cannot find module './…'" and 1,043 "Cannot find name".
4. **Turned off in Marshell only:**
   - the synced plugins (engineering, design, humanizer);
   - the claude.ai skills (docx, pptx, xlsx, pdf, docs, the browser and computer-use guides, deep-research);
   - the claude.ai connectors (Claude Docs and the rest);
   - five bundled skills: claude-api, claude-approvals, dataviz, plugin-authoring and run.
5. **Docs MCP servers:** Microsoft Learn and Context7, both remote HTTP with no key.
6. **Third-party skills:** frontend-design only. good-css, web-design-guidelines and Trail of Bits' rust-review were not picked.
7. **Hooks:** a pre-merge gate, `CARGO_BUILD_JOBS=4` and a resume note. rustfmt-on-edit was not picked.
8. **How the plugins arrive:** vendored into `.claude/skills/` at pinned commits, so every clone and worktree has them with no install.
9. **The guards on error:** guard-shell and guard-files block when they fail (`onFailure: "block"`).
10. **Final validation:** before the merge, a Fable agent at xhigh effort reviews and validates the whole setup.

## Facts the design rests on

- **A plugin in `.claude/skills/<name>/.claude-plugin/plugin.json`** loads as `<name>@skills-dir` after the workspace trust dialog, with no install. A marketplace plugin enabled in `.claude/settings.json` needs `claude plugin install … --scope project` in every clone.
  - Docs: plugins/loading, "Plugins shared through a repository" and "Enabled in project settings but not installed".
  - Plugin hooks and MCP servers load. Monitors don't.
- **`syncClaudeAiSkills: false`** is "Not read from project settings": it goes in `.claude/settings.local.json`, which hides the synced skills for that workspace. This is the binary's own description of the setting.
- **`disableClaudeAiConnectors: true`:** "a project can opt out".
- **`skillOverrides`** applies to bundled, personal and project skills, not plugin skills. That's why the synced plugins are turned off through `enabledPlugins` with `"<name>@synced": false`.
- **On a PreToolUse hook,** a timeout or crash lets the call through unless `onFailure` is `"block"` (v2.1.295 and later; hooks doc).
- **Chrome DevTools MCP:**
  - 1.14.0 is the latest release, published on npm 2026-11-24.
  - The flags `--browser-url`, `--no-usage-statistics` and `--no-performance-crux` and the variables `CHROME_DEVTOOLS_MCP_NO_USAGE_STATISTICS`, `…_NO_UPDATE_CHECKS` and `…_NO_CONFIG_DISCOVERY` are in its docs. `--category-memory` is on by default.
  - Every page tool takes a required `pageId`, so `select_page` (which has `bringToFront`) isn't needed.
- **Upstream pins, all the newest on 2026-11-28:**
  - superpowers v7.0.2, `22f0b463e7a5e579904dd6211a520321035526f7`, MIT;
  - typescript-native-lsp v2.2.0, `0655ebf`, MIT, no runtime dependencies, needs Node 22.18 or newer (Node 26.8.1 here);
  - frontend-design, last changed in `anthropics/claude-plugins-official` at `30202c7` (2026-10-26), Apache-2.0.
- **Superpowers 7.0.2** keeps its ledger at `<repo-root>/.superpowers/sdd/<plan-basename>/progress.md`, which is the path the old session-start hook read. `.superpowers/` is already gitignored.
- **Superpowers' using-git-worktrees** prefers a native worktree tool and the `.worktrees/` folder, but says explicit instructions win. `CLAUDE.md` gives them; see the worktree-ledger-lost lesson.
- **The build can't see vendored code:** `tsconfig.json` includes only `src`, and Vitest excludes `.claude/**`. `.gitattributes` is `* text=auto eol=lf`, which suits `run-hook.cmd`, because the plugin runs it with `shell: bash`.
- **The dependency policy (SCOPE.md):**
  - Nothing here ships in the app, so there's no `THIRD_PARTY_NOTICES.md` entry and no lockfile change.
  - Each piece has an active upstream and an MIT or Apache-2.0 licence.
  - The network access is the docs servers' purpose. Chrome DevTools MCP's telemetry is off.

## Files

### `.claude/settings.json` (replaced)

```json
{
  "$schema": "https://json.schemastore.org/claude-code-settings.json",
  "env": {
    "CARGO_BUILD_JOBS": "4"
  },
  "disableClaudeAiConnectors": true,
  "enabledPlugins": {
    "superpowers@skills-dir": true,
    "rust-analyzer@skills-dir": true,
    "typescript-native-lsp@skills-dir": true,
    "design@synced": false,
    "engineering@synced": false,
    "humanizer@synced": false
  },
  "skillOverrides": {
    "claude-api": "off",
    "claude-approvals": "off",
    "dataviz": "off",
    "plugin-authoring": "off",
    "run": "off"
  },
  "enabledMcpjsonServers": ["webview", "microsoft-learn", "context7"],
  "permissions": {
    "deny": [
      "Read(~/.claude/.credentials.json)",
      "Read(~/.codex/auth.json)",
      "Read(~/.marshell/run/endpoint.json)",
      "Read(**/.env)",
      "Read(**/.env.*)",
      "mcp__webview__new_page",
      "mcp__webview__close_page",
      "mcp__webview__select_page"
    ]
  },
  "hooks": {
    "SessionStart": [
      {
        "matcher": "startup|resume|compact|clear",
        "hooks": [
          { "type": "command", "command": "node \"${CLAUDE_PROJECT_DIR}/.claude/hooks/session-start.mjs\"", "timeout": 5 }
        ]
      }
    ],
    "PreToolUse": [
      {
        "matcher": "Bash|PowerShell",
        "hooks": [
          { "type": "command", "command": "node \"${CLAUDE_PROJECT_DIR}/.claude/hooks/guard-shell.mjs\"", "timeout": 30, "onFailure": "block" },
          { "type": "command", "command": "python -I -S ~/.claude/skills/pre-merge-review/gate.py check; exit 0", "timeout": 30 }
        ]
      },
      {
        "matcher": "Edit|Write|MultiEdit|NotebookEdit",
        "hooks": [
          { "type": "command", "command": "node \"${CLAUDE_PROJECT_DIR}/.claude/hooks/guard-files.mjs\"", "timeout": 5, "onFailure": "block" }
        ]
      }
    ]
  }
}
```

- **typescript-native-lsp:** its `enabledPlugins` line, and its folder, stay only if Task 4's probe passes.
- **The gate line** is the one the old global setup registered (claude-setup before `a61d76d`). `; exit 0` keeps a missing Python or gate file from blocking every shell call. The gate itself refuses a merge when it can't decide.

### `.claude/settings.local.json` (untracked; this checkout and each worktree)

```json
{ "outputStyle": "default", "syncClaudeAiSkills": false, "syncClaudeAiPlugins": false }
```

`.worktreeinclude` already lists it for EnterWorktree worktrees. A worktree made with `git worktree add` gets a copy by hand, as `CLAUDE.md` says.

### `.mcp.json` (new)

```json
{
  "mcpServers": {
    "webview": {
      "command": "cmd",
      "args": ["/c", "npx", "-y", "chrome-devtools-mcp@1.14.0", "--browser-url=http://127.0.0.1:9333", "--no-usage-statistics", "--no-performance-crux"],
      "env": {
        "CHROME_DEVTOOLS_MCP_NO_USAGE_STATISTICS": "1",
        "CHROME_DEVTOOLS_MCP_NO_UPDATE_CHECKS": "1",
        "CHROME_DEVTOOLS_MCP_NO_CONFIG_DISCOVERY": "1"
      }
    },
    "microsoft-learn": { "type": "http", "url": "https://learn.microsoft.com/api/mcp" },
    "context7": { "type": "http", "url": "https://mcp.context7.com/mcp" }
  }
}
```

### Vendored plugins and skills (new)

- **`.claude/skills/superpowers/`:** `git archive 22f0b46` of `.claude-plugin/plugin.json`, `hooks/hooks.json`, `hooks/run-hook.cmd`, `hooks/session-start`, `skills/` and `LICENSE`, byte for byte, plus `VENDOR.md`.
- **`.claude/skills/frontend-design/`:** a plain project skill, invoked as `frontend-design`. It holds `SKILL.md` and `LICENSE.txt` from `anthropics/claude-plugins-official` `plugins/frontend-design/skills/frontend-design/` at the commit fetched, plus `VENDOR.md`.
- **`.claude/skills/typescript-native-lsp/`** (Task 4): `.claude-plugin/plugin.json`, `.lsp.json`, `scripts/` and `LICENSE` at `0655ebf`, plus `VENDOR.md`.
- **`.claude/skills/rust-analyzer/.claude-plugin/plugin.json`:** the manifest from the removed `.claude/marketplace/rust-analyzer`, unchanged but for the version (`1.1.0`):
  ```json
  {"name":"rust-analyzer","description":"rust-analyzer for Marshell: checks in target/rust-analyzer with 4 jobs, so it never blocks or races cargo's own builds","version":"1.1.0","author":{"name":"Doofess"},
   "lspServers":{"rust-analyzer":{"command":"rust-analyzer","extensionToLanguage":{".rs":"rust"},"initializationOptions":{"cargo":{"targetDir":true,"extraEnv":{"CARGO_BUILD_JOBS":"4"}}}}}}
  ```

Each `VENDOR.md` gives:

- the upstream URL, commit, date and licence;
- the exact list of files copied, with "unchanged";
- the refresh steps: shallow-clone the new tag into a fresh scratch folder, `git archive` the same paths over the folder, review the diff, and commit with the new commit hash.

### Hooks

- **`.claude/hooks/session-start.mjs` and `session-start.test.mjs`:** restored from `27a7669c^`. They print the branch, the uncommitted count, and each `.superpowers/sdd/*/progress.md` ledger's plan, last line and next task. The output is capped at 15 lines, and the hook fails open. `pnpm test:claude` already runs every `.claude/hooks/*.test.mjs` in CI.
  - The reviews later added the local-settings warning (pass 2).
  - The pre-merge review added these:
    - a detached HEAD is named as such;
    - "unknown" replaces a count when git fails;
    - only a line that starts `Task N: complete` counts;
    - a plan path with spaces is read whole.
- **guard-shell and guard-files:** first planned as unchanged, apart from `onFailure: "block"` in the settings. The reviews then added guard-shell's S9 (read-only agy runs) and three more folders for guard-files' F4 (`~/.gemini`, `~/.copilot`, `~/.qwen`). See "Final review, pass 3" and "Pre-merge review" below.

### Agents (new)

- **`.claude/agents/marshell-reviewer.md`:** restored from `27a7669c^` unchanged: Opus, xhigh effort, read-only tools, Marshell's checklist, and the Critical, Important and Minor grades.
- **`.claude/agents/worker.md`:** Sonnet, medium effort. The body:
  ```markdown
  Do what the brief says, nothing more. If the brief is ambiguous or wrong against the code, take the smallest reading that fits it and say which one you took.

  On top of AGENTS.md and SCOPE.md:
  - Run cargo with `-j 4`; more jobs run rustc out of memory on this PC. Run checks in the foreground, one per call.
  - Never run `git checkout`, `git restore`, `git reset` or `git stash`, and never revert a file the brief doesn't name: other changes in the tree belong to someone else.
  - Put scratch files only in the folder the brief names. Delete nothing outside it, and never `rm -rf` a path built from a variable.
  - Never start `pnpm tauri dev`, and never stop a process you didn't start.
  - Edit files with Edit and Write, not with a script that rewrites them.
  - Don't commit unless the brief says so.

  Keep output small: run tests with quiet flags and read only the failures, and read only the excerpts you need.

  Report in a few lines: the files you changed, each test command with its result line, and any failure or open question.
  ```

### Skills (edited)

- **`marshell-live-check`, "Drive it":** rewritten for Chrome DevTools MCP, and finalised against Task 9's live check.
  - Call `list_pages`, then pass the app page's `pageId` on every call. `select_page`, `new_page` and `close_page` are denied, with the reason.
  - `evaluate_script` comes first for reading state, then `take_snapshot` (Chromium's accessibility tree, with uids for `click` and `fill`). A screenshot is only for judging the look, with `filePath` in the scratch folder.
  - Keys go through `press_key`.
  - `emulate` sets `forcedColors`, `prefersReducedMotion` and `colorScheme` in one call, since each call replaces the last. Record it as "emulated (not a real high-contrast theme)".
  - Audits: `lighthouse_audit` with `mode: "snapshot"` only, because `navigation` reloads the app. axe-core goes in through `evaluate_script` `sourcePath` if Task 9 shows it works.
  - `navigate_page` is for `type: "reload"` only.
  - `list_console_messages` shows CSP errors.
- **`marshell-ship`:**
  - `cargo test --workspace -j 4`.
  - "Run each command in the foreground, one per call".
  - `superpowers:systematic-debugging`.
  - CI is watched in the foreground (`gh pr checks <n> --watch` with a 10-minute timeout, repeated) instead of in the background.
  - A new step before the merge: follow the pre-merge-review skill; the gate refuses an unreviewed merge.
  - After the merge, the pull uses ExitWorktree `keep` when this session entered the worktree, then `git pull --ff-only` in the main checkout. Otherwise the user runs `git -C C:/dev/Airport pull --ff-only` in a terminal outside Claude Code.
  - Cleanup also deletes the plan's ledger.

### `CLAUDE.md` (edited; stays under 200 lines)

- **"How a slice runs":** back to five steps.
  1. Questions.
  2. The plan, in `docs/superpowers/plans/` via `superpowers:writing-plans`, on a `phase-<x>` branch in its own worktree.
  3. `superpowers:executing-plans` or `subagent-driven-development`, with the ledger path. After compaction, trust the ledger and `git log`. The SessionStart hook prints the next task.
  4. The live check.
  5. `marshell-reviewer` and one fix pass, then `marshell-ship`, which includes the pre-merge review.
- **New "Worktrees" section:**
  - Make a worktree with `git worktree add .claude/worktrees/<name> -b <branch> origin/main` from the main checkout.
  - Copy `.claude/settings.local.json` into it, then EnterWorktree with `path`.
  - Run `pnpm install` and `pnpm fetch:conpty` in a new worktree.
  - In a worktree session, git runs as plain single commands from the worktree. Git aimed at the main checkout, mixed with `$(...)`, or naming a sibling worktree is refused (1,231 refusals in past sessions); anything more complex goes in a script file.
  - These rules override using-git-worktrees' tool and folder.
- **New "Subagents" section:** the removed text, restored. It covers the worker brief, the effort rule for high-risk code, Explore and Plan not loading `CLAUDE.md`, and checking every report.
- **New "Tools" section:**
  - what is vendored, and where;
  - `docs/PLAN.md` and `.claude/rules/ui.md` win over frontend-design;
  - the language servers, with cargo and `pnpm build` deciding when they disagree;
  - the three MCP servers. Queries to Microsoft Learn and Context7 name a library or API and a topic, never project details, paths or code;
  - `CARGO_BUILD_JOBS`;
  - edit files with Edit and Write rather than a Python or shell heredoc, which fails often here (255 failures) and skips the file guard;
  - the pre-merge gate.
- **"Compact instructions":** also keep the ledger path.

## Tasks

1. **Vendor superpowers.** Check that the clone's HEAD is `22f0b463…` and that its tree is clean. `git archive` the listed paths into `.claude/skills/superpowers/` and write `VENDOR.md`.
2. **Vendor frontend-design.** Shallow-clone `anthropics/claude-plugins-official` into a fresh scratch folder, note its HEAD, copy the two files and write `VENDOR.md`.
3. **The rust-analyzer plugin manifest.**
4. **The TypeScript 7 plugin probe.** Vendor it at `0655ebf` and run headless sessions with `--plugin-dir`.
   - One session starts in the worktree, one in the main checkout working on the worktree's files.
   - Each creates a probe file under `src/` that has one correct relative import and one deliberate type error.
   - Read the transcript's `diagnostics` attachments. The pass is exactly the deliberate error, and no "Cannot find module './…'" or "Cannot find name".
   - Delete the probe files by literal path. If it fails, drop the folder and its `enabledPlugins` line, and record why in the PR.
5. **`.mcp.json` and both settings files.**
6. **Hooks:** restore session-start, and run `pnpm test:claude`.
7. **Agents.**
8. **`CLAUDE.md` and the `marshell-ship` edits.**
9. **Live check (`marshell-live-check`)** against a fresh scratch folder.
   - A headless `claude -p --strict-mcp-config --mcp-config .mcp.json --allowedTools "mcp__webview__*"` session runs the following tools against the app's page:
     - `list_pages`;
     - `take_snapshot`;
     - `evaluate_script` (inline, and axe-core through `sourcePath`);
     - `press_key`;
     - `emulate` with forced colors;
     - `lighthouse_audit` with `snapshot`;
     - `take_screenshot` into the scratch folder;
     - `list_console_messages`.
   - Check the session's tool list for the categories.
   - Rewrite "Drive it" from the results. The findings go in `docs/research/2026-11-28-chrome-devtools-mcp-live-check.md`.
   - Stop only what the check started.
10. **Headless verification** from the worktree (`claude -p --no-session-persistence --model haiku`, each one a few turns):
    - **Settings:** `CARGO_BUILD_JOBS` reads 4 in Bash.
    - **Skills and connectors:**
      - the five bundled skills are absent from the skill list;
      - the synced plugins' skills are absent;
      - the claude.ai skills are absent;
      - no `mcp__claude_ai_*` tools are present.
    - **The resume note:** the session-start note appears.
    - **The guards:** guard-shell refuses `taskkill /IM foo.exe`. A deliberately broken guard path, in a scratch `--settings` copy, blocks under `onFailure: "block"`.
    - **The gate:** it refuses `gh pr merge 1` with no record.
    - **Plugins:** superpowers, rust-analyzer and typescript-native-lsp load. rust-analyzer answers a hover in `crates/core/src/lib.rs`.
    - **MCP:** Microsoft Learn answers a "ConPTY" search, and Context7 resolves "tauri".
    - **A finding:** if skills-dir plugins don't load headless because the worktree isn't trusted, say so. The user then runs the interactive check (`claude` in the worktree, accept trust, `/plugin` and `/mcp` and `/context`). Otherwise the same check runs from the main checkout after the merge.
11. **Fable final review**, xhigh effort, by the agent type `general-purpose` with `model: fable`. It gets the goal, the decisions, this plan, the diff, and the paths to the verification outputs, with no verdict of mine. It reviews and re-runs the checks it doubts. Its findings are triaged, and fixed or answered, before the PR merges.
12. **Ship** with `marshell-ship`.
    - The PR's "Live check" section links the research note.
    - CI runs as usual.
    - This merge can't be gated yet, because the hook is on the branch; the Fable review stands in for it.
13. **After the merge:**
    - write `"syncClaudeAiSkills": false` and `"syncClaudeAiPlugins": false` into the main checkout's `.claude/settings.local.json`, keeping its other keys, because every new worktree copies that file;
    - update the memory notes `tool-setup-pending` and `next-slice-maintenance`;
    - check from the main checkout;
    - list the scratch folders and the worktree for the user's OK before anything is deleted.

## Known limits

- Vendored code doesn't update itself. A refresh is a PR, following each `VENDOR.md`.
- **Skills-dir plugins** load only in a trusted folder, and a headless run doesn't grant trust.
- **The pre-merge gate** depends on the global `pre-merge-review` skill being installed. Without it the hook does nothing.
- **The 6aa-1 branch** was cut before #229. Merging it after this PR may conflict in `CLAUDE.md`, so take this branch's version.
- Context7 without a key has a low rate limit: 1,000 calls a month on the free plan.
- **Other CLIs read some of these files.** By the repo's research notes (not run), Copilot CLI loads `.mcp.json` in a trusted folder and the `hooks` and `enabledPlugins` of `.claude/settings.json`, and Qwen Code reads `.mcp.json` after approval.
  - The deny rules for the webview tools are Claude Code's, so `AGENTS.md` states the rules for every agent: webview for live checks only, no `select_page`, `new_page` or `close_page`, no project details in docs queries, and the merge gate.
  - How Copilot treats `superpowers@skills-dir` in `enabledPlugins` is unknown.
- **agy's own allow list** lets exact allow-listed commands run even in plan mode. `agy-ask` empties it for each run with `--settings '{"permissions":{"allow":[]}}'`, which was tested.

## Changes after the reviews (2026-11-28)

Three reviews ran: a fresh Plan agent, Antigravity in two passes, and, before the merge, the Fable final review. The user answered three more questions.

### More decisions from the user

11. **Token cost:** more than the previous setup is fine. The plan's own cost-cutting choices are reversed: `--no-category-memory` is gone, and `--memoryDebugging` turns on the full set of 14 heap-snapshot tools; without it, 1.14.0 offers only `take_heapsnapshot`. The user's own trims stand.
12. **`CLAUDE.md`:** the user's draft replaces the planned text, with these fixes:
    - the wording on vendored plugins;
    - "Rulings, not stalls" named as overridden;
    - `live-check.ps1 start` named in Live check;
    - the agy rows added.
    The draft settles the Plan review's finding 6: each slice runs in a fresh `claude` session started inside its worktree.
13. **Gotchas:** they move to `AGENTS.md`, because every agent needs them. The `.claude/rules` citations now read "(AGENTS.md, Gotchas)".
14. **Live checks:** every results table gets a required Console row.
15. **Antigravity as a helper:** the `agy-ask` skill runs agy headless in read-only plan mode for side work (sweeps, long reads, web research), and sometimes as a second reviewer on high-risk slices. It never codes, edits or decides.
16. **Follow-up issues:** `.agents/rules/marshell-development.md` drift, and the folder rules in `.claude/rules` that only Claude sees.

### What the probes showed

- **typescript-native-lsp passes.** The debug log shows TypeScript 7.0.2 resolved from the worktree's `node_modules`. It published 0 problems for a clean file with a relative import, and exactly 1 after an Edit added a type error. A headless run doesn't deliver diagnostics to the model, because they're queued for the next turn.
- **Plugins in `.claude/skills/` load headless from the worktree.** The main root's trust covers it. superpowers' SessionStart hook ran on Windows, and rust-analyzer's LSP loaded.
- **agy:** with `--mode plan --sandbox -p`, it read repo files and searched the web correctly. It refused a write in plan mode.
- **The gate** refuses a made-up `gh pr merge 999999` when it's fed hook-shaped input. `marshell-ship` now proves the gate is live with `echo gh pr merge 999999`, which a live gate refuses.
- **Line endings (Antigravity's finding):** `git archive` had applied this PC's `core.autocrlf`, so every vendored text file was CRLF. The trees were re-exported with `-c core.autocrlf=false -c core.eol=lf`. All 85 superpowers files, 12 typescript-native-lsp files and 2 frontend-design files now match upstream's blob hashes. The twelve superpowers scripts that are 100755 upstream get `git update-index --chmod=+x`.

### Review findings folded in

- guard-shell's timeout is 30 s, because the S8 commit check can take 13 s.
- `.claude/worktrees/` is in `.gitignore`.
- The worker commits when its brief says so; Superpowers task briefs end with a commit step.
- `marshell-ship`:
  - foreground checks, one per call, and `-j 4`;
  - CI watched in the foreground;
  - a check that the gate is live, then pre-merge-review and `--match-head-commit`;
  - the pull after the merge is tried once, and otherwise run by the user outside Claude Code;
  - the ledger deleted after the merge.
- The live-check "Drive it" section is rewritten for Chrome DevTools MCP. It uses `pageId` on every call. The scratch folder sits under `%TEMP%`, because the server reads and writes files only there and in the working folder.

### Final validation (2026-11-28)

- **Live check:** Chrome DevTools MCP drives the dev app's WebView2: page, snapshot, evaluation, keys, forced colors, axe-core, Lighthouse, screenshot and console all passed. Details in `docs/research/2026-11-28-chrome-devtools-mcp-live-check.md`. It also found a product accessibility issue: the Doctor button's label-in-name mismatch.
- **Headless startup event from the worktree:**
  - `CARGO_BUILD_JOBS=4`;
  - microsoft-learn and context7 are connected and answered queries;
  - webview starts with port 9333 closed and attaches to the app on its first tool call. A first run showed `pending` while npx downloaded the package; later runs showed `connected`;
  - no `claude_ai` tools (the debug log says "Disabled via disableClaudeAiConnectors setting");
  - no claude.ai skills and none of the five turned-off bundled skills. A control session from an empty folder lists exactly those 14, so `skillOverrides` and `syncClaudeAiSkills: false` are what hide them;
  - no synced plugins either, but that proves nothing about `@synced: false`: the global synced store was already empty (see the live-check note's finding 4);
  - superpowers, rust-analyzer and typescript-native-lsp loaded as `@skills-dir`, with no plugin errors.
- **Hooks:** the gate refused `echo gh pr merge 999999`, guard-shell refused `taskkill /IM`, and a broken guard path blocked under `onFailure: "block"`.
- **Still open,** for the first interactive session after the merge:
  - `/mcp`: that `enabledMcpjsonServers` approves the three servers without a prompt;
  - `/plugin`: no synced plugins load. The user has since removed them on claude.ai. If they come back, the local `syncClaudeAiPlugins: false` hides them in Marshell, which is the documented switch, and the project's `"<name>@synced": false` keys back it up.

### Final review, pass 2 (Fable, xhigh), and its fixes

- **Heap tools:** 13 of the 14 heap-snapshot tools need `--memoryDebugging`, which `.mcp.json` now passes; the flag was checked in 1.14.0's `--help`.
- **Synced plugins:** the documented switch, `syncClaudeAiPlugins: false`, works only from `.claude/settings.local.json`. It is now beside `syncClaudeAiSkills` there.
  - `CLAUDE.md` names both keys.
  - Task 13 writes them into the main checkout's file.
  - `session-start.mjs` warns when a checkout with `.claude/settings.json` lacks either key, with 4 new tests: 10 of 10 pass.
- **Other CLIs:** `AGENTS.md` gets "Tool files other agents load", with the webview, docs-query and merge-gate rules, because Copilot CLI and Qwen Code read `.mcp.json` and Copilot loads the hooks. Known limits records the exposure.
- **`marshell-ship`:** `--match-head-commit` takes the full `headRefOid`, and the Checks template has `-j 4`.
- **`CLAUDE.md` step 1:** no visual companion. Its scripts kill a PID read from a file and `rm -rf` a folder from a variable, out of the guards' sight.
- **`agy-ask`:** a probe showed that an allow-listed command (`agy --help`) runs headless even in plan mode. `--settings '{"permissions":{"allow":[]}}'` stopped it, and reads still worked. The skill's command now passes it, and never drops plan mode or the sandbox.
- **The synced store:** the user removed those plugins on claude.ai. That explains the empty list the probes fetched; the probes didn't cause it.

### Final review, pass 3 (Fable, xhigh), and its fixes

- **`agy-ask`:** the brief sat inside the `-p` double quotes, so Bash ran backticks or `$(...)` in it before agy started, out of the guards' sight. Now the brief always goes in a scratch file, and `-p` carries only "Read <path> and do what it asks."
- **The webview's startup state:** it shows `connected` with no dev app. The earlier `pending` was npx's first download. Corrected here, in the live-check note and in the laptop file.
- **The prose never-rules are now enforced:**
  - `Skill(superpowers:diagnosing-superpowers)` is a deny rule;
  - guard-shell rule S9 refuses an `agy` print run without `--mode plan`, `--sandbox` and an empty `--settings` allow list, and any `--dangerously-skip-permissions`. 17 tests.
- **guard-files F4** also covers `~/.gemini`, `~/.copilot` and `~/.qwen`, as SCOPE.md's "other agents' config folders" says. 2 tests.
- **`--redactNetworkHeaders`** keeps the loopback bearer token out of `get_network_request` results.
- **Hard-coded paths:** `marshell-ship` names the main checkout by `git worktree list`, and the live-check skill names the claude-setup template without the desktop's path.
- **The laptop file (outside the repo):**
  - its checks run in the new session, with the two screens the user reads out;
  - its local settings file is created only when missing;
  - the agy rules are added.
- **`AGENTS.md`** cites the research note for Copilot's loading of the hooks.
- **Not changed:** the bundled `deep-research` skill. Decision 4 named the claude.ai copy (`anthropic-skills:deep-research`), which is hidden.

### Final review, pass 1 (Fable, xhigh), and its fixes

- **The synced store** was emptied during the probes. Reported to the user, and recorded in the live-check note as finding 4. No further `--plugin-dir` probes against the real config.
- **`agy-ask`:** headless agy auto-denies every file write and terminal command, and one denial ends the run with no output. The answer now comes on stdout, the brief forbids writes and commands, and the failure signature is documented.
- **`@synced: false`** is unproven, so it moved to "Still open" above.
- **Telemetry:** the brainstorming companion embedded a remote logo, which upstream calls telemetry. `SUPERPOWERS_DISABLE_TELEMETRY=1` is now in `env`.
- **Minor:**
  - typescript-native-lsp's tag commit is `8af7fa4`; the files come from the docs-only `0655ebf`;
  - the Node versions are clarified;
  - the content-mappers limit is recorded;
  - the live-check time range is corrected;
  - `diagnosing-superpowers` is marked never to run;
  - the refresh steps now pass `-c core.autocrlf=false`.

### Pre-merge review (/code-review high on PR #232 at fd832691), and its fixes

All eight findings were real, and all were fixed:

- **S9 (Important):**
  - a repeated `--mode` or `--settings`, `--no-sandbox` or `--sandbox=…` now fails the check;
  - agy behind `cmd /c`, `bash -c`, `pwsh -c`, Start-Process or npx gets the same checks;
  - 29 tests.
- **session-start (Important):**
  - when git fails or times out, the note says "Branch unknown" or "uncommitted files unknown", never "0 uncommitted files";
  - `git status` has most of the 5 s budget.
- **session-start (nits):**
  - a detached HEAD reads "Detached HEAD at <sha>, not on a branch";
  - the ledger match is anchored to `^Task N: complete`;
  - a plan path with spaces keeps its file name;
  - 14 tests.
- **`marshell-ship` step 6:** no git against the main checkout from a worktree session; the user runs the pull.
- **This plan's Hooks section:** no longer calls the guards unchanged.

### Pre-merge review, round 2 (at 6094ef04), and its fixes

- **S9 becomes an allowlist** (3 Important findings). The review found more spellings that the per-spelling checks missed: `timeout agy`, `agy.cmd`, `iex`, `npm exec`, `wsl`, stdin input instead of `-p`, and extra keys in `--settings`.
  - Now any shell command that names agy as a program is refused, except `agy --version`, `--help` and `models`, and the agy-ask line's exact shape.
  - That shape is: called directly; `--mode plan`, `--sandbox`, `--settings` equal to `{"permissions":{"allow":[]}}` and one `-p` prompt, each once; a few harmless flags; output redirects only.
  - 49 tests.
  - The price: a shell `grep agy` is refused too, so the message points to the Grep tool. Heredoc bodies are stripped first, so commit messages written with `-F` aren't affected.
- **session-start (nits):**
  - its git calls pass `windowsHide`, so no console window takes focus;
  - the timeouts total 3.2 s, under the hook's 5 s;
  - a ledger past its plan's last `### Task N` says "all N tasks complete; next: the final review";
  - 15 tests.
- **Not changed:** the false refusals of text that only mentions agy (`bash -c "grep … agy …"`). They are the cost of the allowlist, and a shell search has the Grep tool as its route.

### Pre-merge review, round 3 (at 4d78c292), and what the user decided

Round 3 found 6 Important ways past S9, each confirmed with a probe:

- a redirect glued to the name;
- `$(...)` or backticks inside the `-p` text;
- a heredoc fed to `bash` or `iex`;
- quote-joined spellings like `a''gy`;
- a flag taken as a value;
- `agy agent`, which the allowlist let through.

It also found 3 nits. The pre-merge-review skill stops after a third round, so the user was asked.

17. **The user chose a wrapper script and a fourth round.**
    - `.claude/skills/agy-ask/run.mjs <brief> <out> [--timeout s]` starts agy itself, from an argument list with no shell and no stdin, with the fixed flags `--mode plan --sandbox --settings '{"permissions":{"allow":[]}}'`, a print timeout and a prompt that only names the brief file. It's tested in `agy-ask-run.test.mjs`, 4 tests. A real run read files correctly. A brief that asked for a write and a command got neither, and agy's settings and version were unchanged.
    - S9 now refuses every agy run from the shell except `agy --version`, `--help` and `models`, on its own. 52 tests.
    - Detection also covers glued redirects and braces, names the tokenizer resolves (`a''gy`), Windows extensions, and heredoc bodies fed to anything but `git` or `gh`.
    - A name built at run time (`x=ag; ${x}y`) can't be read from the text. S9 catches mistakes, not deliberate evasion, which `CLAUDE.md` forbids.
18. **The user moved three shared rules to `AGENTS.md`:**
    - every branch in its own worktree, with the main checkout on `main`;
    - another slice's worktree and ledger are never yours;
    - a real finding is fixed with a test that fails without it.

    `CLAUDE.md` keeps the Claude-specific how.
- **Nits fixed:**
  - the resume note lists the checkout's own ledgers before the worktrees', so the line cap can't drop them (test);
  - `AGENTS.md` says the `webview` entry is Windows-only (`cmd /c npx`).

### Pre-merge review, round 4 (at b2e6d33c), and what the user decided

Round 4 found 2 Important issues and 6 nits, all real.

19. **The user chose:** fix all, then one focused round 5. If round 5 finds nothing Important, the PR merges and any nits go into a follow-up issue.

- **S9's text exemption (Important, and a nit):** the heredoc exemption looked only at the first program, so `git status && bash <<EOF` got through. Now text that mentions agy is data only under three conditions (10 more tests):
  - every program in the command is `git`, `gh` or a folder change;
  - no `$(` or backtick appears outside heredoc bodies;
  - no backtick or `$(` appears inside an expanding heredoc (an unquoted `<<EOF` or `@"`).

  So `cd … && git commit -F -` and `git commit -m "… agy …"` work, and `git commit -m "$(agy …)"` is refused. The S9 message names the route for such text.
- **The pre-merge gate (Important):** it now has `onFailure: "block"`, so a gate that times out or crashes refuses the merge. A missing Python still exits 0 through `; exit 0`.
- **`run.mjs`:**
  - its output goes only to a file under the temp folder, so a repo file or real config can't be the target;
  - a folder is refused as the output;
  - the brief and the output are compared without case on Windows;
  - the timeout is capped at 500 s, so the whole script stays under the Bash tool's 600 s;
  - 6 tests.
- **The live-check note** says `--memoryDebugging` and `--redactNetworkHeaders` were added after the attach check, and records the later startup check with them.
- **The grading order moved** from `CLAUDE.md` to `AGENTS.md` (Working rules), because every agent's reviewers need it.

### Pre-merge review, round 5 (at c57a0052), and the finish

Round 5 found 2 Important issues and 5 nits.

20. **The user chose:** fix all, merge, and a follow-up issue (#233) for the rest.

- **S9's git exemption:** a mention of agy in a git or gh command is data only in a message slot: `-m`, `--message`, `--grep`, `--title` or `--body` of git commit, tag, notes, log or show, or gh pr or issue, or a heredoc body fed to one. git can otherwise start agy itself, through `-c alias.x='!agy'`, `-c core.editor`, `GIT_EDITOR=`, `rebase -x`, `bisect run`, `submodule foreach` or `config`, so those are refused.
- **stripBodies:** it ignores a `<<EOF` inside quotes or after a `#` comment. The lines after it reach every rule, not only S9, and a test proves it for S1.
- **More spellings:** backslash escapes and brace expansions are spelled out before matching (`ag\y`, `{a,}gy`).
- **`run.mjs`** refuses an output file that is a symlink or has a second hard link.
- **`AGENTS.md`**'s worktree rule no longer names Claude Code's folder.
- **Left for #233:** S9's limit (a text guard can't stop a name built at run time), refused harmless lookups (`Get-Process agy`), and the resume note's `--git-common-dir` timeout.
- **The review record:** all five rounds' triage is recorded against `c57a0052`, the last commit a review saw (gate comment on PR #232). The round-5 fixes come after it, so the user merges that head (pre-merge-review: "a merge without review, they run themselves").
