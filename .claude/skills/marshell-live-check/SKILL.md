---
name: marshell-live-check
description: Use when a spec's criteria need the real Marshell app (pnpm tauri dev): its live check, or reproducing a UI bug. The live checker agent runs it.
---

# Marshell live check

A live check runs the dev app against scratch homes, drives the webview over CDP, writes what it found to `docs/research/`, and stops only what it started. The person's desktop runs real work beside it (other Claude sessions, Photoshop, the Codex app), and their real `~/.claude`, `~/.codex` and `~/.marshell` must come out untouched.

The live checker agent runs it, under its own file's rules. Where a step below says to ask the user, the live checker stops and reports the question, leaving the app running. A check that needs real input (see Desktop input) is left to the lead, who runs it with the user.

## Start

1. Pick a NEW literal scratch path under the session scratchpad, for example `<scratchpad>\lc-5b-1`. Never reuse or delete an old one to get a clean start; take the next number. Never name it `.marshell`. In a fresh worktree, run `pnpm install` and `pnpm fetch:conpty` first.
2. Note `~/.claude/settings.json`'s modified time, and the newest entries of `~/.claude/projects/` and `~/.claude/sessions/`: a real `claude.exe` that slipped past the scratch home writes there first.
3. Start the app from the checkout under test:
   ```
   pwsh -NoProfile -File .claude/skills/marshell-live-check/live-check.ps1 start -Scratch <literal path>
   ```
   It creates `mh` (`MARSHELL_HOME`), `cc` (`CLAUDE_CONFIG_DIR`), `cx` (`CODEX_HOME`, so History's importer never reads the real `~/.codex`) and `home\Marshell\proj\.claude\settings.local.json` seeded with `{}` (`MARSHELL_CLAUDE_SETTINGS`; `proj` sits in the scratch default folder, a scratch root, where a dev build may write its instruction files), starts `pnpm tauri dev` through the machine-wide cargo lock with CDP on port 9333, logs to `dev.out.log` and `dev.err.log`, and records the root PID (the lock's `node.exe`) in `pids.json`. It refuses a non-empty folder. `-Seed <folder>` first copies `<folder>\cc` and `<folder>\cx` into the new `cc` and `cx`, for hand-written transcripts and rollouts the app should find on its first run. `-CodexAuth` copies `~/.codex/auth.json`, and nothing else from the real Codex home, into `cx` so a real Codex can sign in; `stop` deletes that copy. `start` always creates `home\.gemini`, and `Desktop`, `Documents` and `Downloads` in `home` for the system's file dialogs, and starts the app with `USERPROFILE` set to `home` (agy has no home variable of its own, and the app writes agy's `settings.json`), with `CARGO_HOME` and `RUSTUP_HOME` pinned to the real ones. `start` and `restart` also set `MARSHELL_DOWNLOADS` to `home\Downloads` and print it: the core asks the system for the Downloads folder, which doesn't follow `USERPROFILE`, so without it "Save screenshot" would write into the person's real Downloads. They set `MARSHELL_DEFAULT_FOLDER` to `home\Marshell` and print it too, for the same reason: the app makes its default folder (`Marshell` in the home folder) at start, and without the variable it would make it in the person's real profile. They set `QWEN_HOME` to `home\.qwen` and print it as well: Qwen Code and the core read it before the profile, so one left in the caller's env would reach a real Qwen home. They set `MARSHELL_LIVE_CHECK=1` and print it: without it a dev build ignores every scratch home and writes no config. `-AgyAuth` also copies `~/.gemini/oauth_creds.json` and `google_accounts.json` (and nothing else from the real `~/.gemini`) into it; `stop` deletes the two copies. `-QwenFake` (port `-QwenPort`, default 47612) starts `fake-openai.mjs`, a scripted OpenAI-compatible model on loopback that logs every request to `qwen-fake.jsonl`; it sets `OPENAI_API_KEY`, `OPENAI_BASE_URL` and `OPENAI_MODEL` for the app and writes `home\.qwen\settings.json` selecting that provider, so Qwen Code runs with no account (slice 6l1 decision 8). A prompt line `RUN <command>`, `WRITE <path>`, `EDIT <path>` or `READ <path>` makes the model call that tool; anything else gets "done". Give file tools absolute paths: Qwen refuses a relative one. `stop` ends the fake model by its recorded PID. The settings also hold `general.enableAutoUpdate: false`: a Qwen that found an update installs it into the real install when its session exits. If a Qwen ever shows "The update will be installed after you exit this session", end it by PID from its `cli-entry.js` down, never with `/quit`. `start` always sets `COPILOT_HOME` to `home\.copilot`. `-CopilotHome <literal path>` puts it in that new, empty folder instead, for a Copilot home outside the user profile (slice 6n2 decision 4); the folder is deleted with the scratch folder at the end of the work. `-CopilotFake` (port `-CopilotPort`, default 47613) runs a second fake model, logging to `copilot-fake.jsonl`, and sets Copilot CLI's BYOK variables (`COPILOT_PROVIDER_BASE_URL`, `COPILOT_PROVIDER_TYPE=openai`, `COPILOT_PROVIDER_WIRE_API=completions`, `COPILOT_MODEL`, `COPILOT_OFFLINE=true`) and a scratch `COPILOT_CACHE_HOME`, so Copilot runs with no sign-in (slice 6n1 decision 6). Its `settings.json` turns `autoUpdate` and `taskbarPresence` off. Plan mode puts `[[PLAN]] ` before the prompt; the fake skips it. `-CodexHome <short literal path>` (60 characters at most, for example `%TEMP%\lc-6a-4-cx`) puts `CODEX_HOME` there instead of `cx`, so a tab opened from the Codex profile can start Codex (see the Codex rule below). It refuses a non-empty folder, and that folder is deleted with the scratch folder at the end of the work. In that scratch `CODEX_HOME` the check may trust Marshell's own hook entries in Codex's `/hooks` (the user's permission, 2026-10-24); the product never does. `-CodexHomeWide` makes no `cx` and sets `CODEX_HOME` to the scratch folder itself, which holds the scratch `USERPROFILE` and `MARSHELL_HOME`, to show the config guard refusing a home that wide (slice 6s decision 6). The scratch folder must then be a literal path outside the real user profile, such as `C:\lc-6s-wide`: the guard always allows the real profile (it reads `dirs::home_dir()`, not `USERPROFILE`), so under `%TEMP%` nothing would be refused. It doesn't go with `-CodexHome`, `-CodexAuth` or `-Seed`. `restart -Scratch <the same folder>` starts the app again on a scratch that `start` used and `stop` has stopped, with the homes `pids.json` records; it creates and copies nothing (no sign-in copy, no fake model) and logs to `dev2.out.log` and `dev2.err.log`. Use it to check what the app does at its next start.
4. Wait until `http://127.0.0.1:9333/json/version` answers. The first Rust build can take minutes, so poll with a Monitor or an until-loop, not a fixed sleep. A call still running at 180 s moves to the background, whatever its `timeout`. Never read the output file of a call that is still running: end the turn, wait for its completion notice, then read the file. "Waiting for the cargo lock" in `dev.err.log` means another command under the lock (a cargo build or a full `pnpm test`) holds it: keep waiting. The app then holds the lock until `stop`, so every other cargo command and full `pnpm test` on this PC, your own too, waits for the whole check: run none while it runs.

## Drive it

The `webview` MCP server, defined in the frontmatter of the live checker's own file (`.claude/agents/live-checker.md`), is Chrome DevTools MCP, attached to the dev webview over CDP with `--browser-url=http://127.0.0.1:9333`. It connects on its first tool call, so start the app first. Its tools are `mcp__webview__*`, loaded through ToolSearch.

- **Find the page:** `list_pages`, then pass the app page's `pageId` (the `http://localhost:1420/` page) on every call.
  - A browser pane's page is listed too; target it only on purpose.
  - `select_page` is denied in the settings and withheld from the live checker, because it can bring the window to the front.
  - `new_page` and `close_page` are denied, because they open and close the app's own webviews.
- **Read state:** `evaluate_script` with a `function` that returns a small JSON value, for example `() => ({ title: document.title, focused: document.activeElement?.getAttribute('aria-label') })`. Pass `waitForStableDom: false` when it only reads.
  - Prefer that to `take_snapshot`, which is Chromium's accessibility tree with the uids that `click`, `fill` and `hover` take.
  - Prefer a snapshot to `take_screenshot`. Take a screenshot only to judge the look, with `filePath` in the scratch folder.
- **Keys:** `press_key`, for example `Control+Shift+P`. It sends CDP key events into the webview only. A CDP click on a session row can leave the pointer over it, and the peek then takes the typed keys: move the pointer onto the terminal before typing.
- **Forced colors, motion and theme:** `emulate` with `forcedColors: "active"`, plus `prefersReducedMotion` or `colorScheme` in the same call, because each call replaces the last one's settings. Turn it off with `forcedColors: "auto"`. Record it as "emulated (not a real high-contrast theme)".
- **Audits:**
  - **Lighthouse:** `lighthouse_audit` with `mode: "snapshot"` and `outputDirPath` in the scratch folder. `navigation` mode reloads the app. Read the Accessibility and Best Practices scores; the SEO and agentic-browsing audits don't apply to the app.
  - **axe-core:** first `evaluate_script` with `sourcePath` set to the checkout's `node_modules/axe-core/axe.min.js` and `format: "script"`. Then `async () => (await axe.run(document)).violations.map(v => ({ id: v.id, impact: v.impact, nodes: v.nodes.length }))`.
- **Console:** `list_console_messages` after each step that loads or changes a view. Every results table has a Console row (see the research note).
- **Reload:** `navigate_page` with `type: "reload"` only. Never navigate the app's page to another URL.
- **Memory:** the heap snapshot tools (`take_heapsnapshot`, `compare_heapsnapshots` and the rest) find leaks across open and close cycles. Save snapshots in the scratch folder.
- **Files:** the server reads and writes files only inside the session's working folder and the temp folder. The session scratchpad is under `%TEMP%`, so a scratch folder there works.
- **If it doesn't attach** (a tool error, or `list_pages` without the app's page): stop and report that the page list lacks the app page; edit no config. Quote the error or the list in the report.

## Rules the past checks taught

- **Claude Code sessions** ignore a PATH shim. Marshell's `pwsh` gets a fresh PATH and runs the real `claude.exe`, so the scratch `CLAUDE_CONFIG_DIR` set by `start` is what keeps Claude itself out of the real `~/.claude`. Marshell is kept out by `MARSHELL_CLAUDE_SETTINGS`: onboarding's "Set up" and the hooks consent install into that scratch file. Before pressing either, read the target path in the preview. Claude then stops at its login. If the check needs a real answer from Claude, ask the user first.
- **Ancestor instructions:** a scratch project under `%TEMP%` sits inside the real user profile, so Claude Code loads the real `~/.claude/CLAUDE.md` as an ancestor file even with a scratch `CLAUDE_CONFIG_DIR` (it only reads it). A check that must see only scratch instructions takes a scratch folder outside the profile, such as `C:\lc-<slice>`, and works in its `home\Marshell\proj`: a dev build writes instruction files only inside its scratch roots. The webview server's files then go under `%TEMP%` (Files, above).
- **Anything that writes a CLI's config** (the config service, a fixture, the `marshell` CLI) runs with `MARSHELL_CLAUDE_SETTINGS` set as well as the scratch homes: `CLAUDE_CONFIG_DIR` doesn't move Marshell's hooks file. First print each adapter's resolved path, or run a preview, and check it is inside the scratch folder. Never run `marshell uninstall --yes` on this PC: it also looks in the real WSL distros, `~/.gemini` and `~/.qwen`.
- **A check that tests a guard or a fence** aims the app at a copy of the home: a folder with the real one's layout outside the scratch roots `start` made, such as `C:\lc-<slice>-fence\home\.marshell`, spelled the same tricky ways (case, a trailing slash). The dev fence allows only those roots (`crates/core/src/config/guard.rs`), so it refuses the copy as it would the real home, and a guard that fails damages only the copy. It never points at a real home (`~/.marshell`, a real CLI home, the real `USERPROFILE`), however the path is spelled: the dev-marker check's run 3 did, and was safe only because the fence held (`docs/research/2026-12-05-dev-marker-live-check.md`, Home). What only the real profile shows, such as a `~` resolved through the OS, is proved in the crate's tests through their home seam; a check that truly needs a real path backs its files up first and asks the user for that run.
- **`/model` and `/effort`** typed into a Claude session write the real `~/.claude/settings.json`, even with a scratch home. Test model and effort with `claude --model <x> --effort <y>` at launch instead. If one slipped through, stop and tell the user: only the changed keys are restored, from the `settings.json` template in the user's `Doofess/claude-setup` clone (`C:/dev/claude-setup` on the desktop).
- **Enter and input:** the agent sessions in a check are ones you start for it. Pressing Enter in one is part of the check, never part of the feature. Never send input to a session the user started.
- **The window's focus:** nothing in a check brings the dev window to the front. A minimized dev window resizes nothing: show it with `ShowWindow` and `SW_SHOWNOACTIVATE` (4), and put it back with `SW_SHOWMINNOACTIVE` (7).
- **Desktop input:** CDP input reaches only the webview. Anything outside it, such as the tray, a native menu, a notification or the window frame, needs real input, which the lead sends with the user, never the live checker. Before any `SetCursorPos`, `mouse_event` or `SendKeys`, check that the target rect is non-empty and belongs to the expected process, and abort otherwise. Prefer UIA Invoke. A stray click once landed in the user's Photoshop.
- **WSL distros are real:** the user's distros hold their own homes. Put a check's CLIs and homes under `/tmp/lc-<slice>` in the distro; creating or removing anything else there (a wrapper in `~/.local/bin`, a `~/.copilot` the Doctor reads) needs the user's OK each time. Run `wsl.exe` from the PowerShell tool, since Git Bash rewrites `/mnt/c/...` arguments. `docs/research/2026-11-21-history-tab-copies-live-check.md` has the recipe.
- **Codex sessions:** under a scratch `CODEX_HOME` this long, Codex 0.163 quits at start with "path must be shorter than SUN_LEN", because its app-server socket doesn't fit. Marshell starts Codex 0.163 and newer with `--no-daemon` (slice 6a decisions 12 and 14), but a Codex typed in a shell tab starts the shared daemon, so give `start` a `-CodexHome` of at most 60 characters, such as `%TEMP%\lc-<slice>-cx`. `-a untrusted` is gone; `-s read-only -a on-request` (Manual mode) makes shell writes ask, because the Windows sandbox can't start a process in the scratch home and every command escalates. Hooks run only after **Trust all and continue** at Codex's start, and trust is keyed by each entry's position in `hooks.json`, so moving a group asks again.
- **Rust edits during a check:** `tauri dev` rebuilds on any change under `crates/` or `src-tauri/` and restarts the app with a new PID and API port. The old tabs' shells and agent CLIs keep running outside the new app's tree, where `stop` won't find them. Read the API port from `endpoint.json` on every call, and after a restart list the agent CLIs outside the tree and stop the check's own by PID. Frontend edits arrive through Vite's hot reload without a restart.
- **`NO_COLOR`:** the tool that runs `start` may carry `NO_COLOR` in its own environment. Tabs would inherit it, CLIs would drop colour, and Qwen's `/theme` would refuse to change, so `start` clears it for the app and prints `NO_COLOR cleared`. The app itself never sets it. `start` clears `WT_SESSION` and `WT_PROFILE_ID` the same way: a tab that inherits them looks like Windows Terminal, and Copilot CLI offers to set Windows Terminal up (issue #100).
- **Antigravity updates itself:** a real `agy` session checks for an update and replaces the real install (`%LOCALAPPDATA%\agy\bin\agy.exe`; the old file stays beside it as `agy.exe.<n>.old`). The scratch `USERPROFILE` doesn't move the install. Note `agy --version` before and after a check that runs real `agy` turns, and tell the user when it changed (slice 7d1: 1.5.14 became 1.5.16 after the first `agy -p`).
- **Non-interactive runs:** a check that only needs what a CLI sends or answers can start each run as its own session, with no typing: `sessions.create(ep, { shell: ['pwsh', '-NoProfile', '-NonInteractive', '-Command', "<cli> -p '<prompt>' *> '<scratch>\out\<name>.txt'"], cwd })` from the frontend's `/src/lib/api/sessions.ts`, over a CDP evaluation. The session inherits the scratch homes. `agy` wants its flags before `-p` (`agy --print-timeout 120s -p '<prompt>'`).
- **Fake agents:** a test copy of fake-agent gets a name no real program has (`codex-marshell-test.exe`) and runs by full path. `cmd` here doesn't search the current folder, so a bare `codex.exe` runs the real Codex.

## Stop

1. Print the tree, and read it before stopping anything:
   ```
   pwsh -NoProfile -File .claude/skills/marshell-live-check/live-check.ps1 tree -Scratch <path>
   ```
2. If it holds an agent CLI (`claude.exe`, `codex.exe`, `node_repl.exe`, `agy.exe`, or the topmost `node.exe` of a Qwen Code), decide which ones this check started. The dev window is on the user's desktop, and they may have used it. Ask about any other.
3. Stop the tree:
   ```
   pwsh -NoProfile -File .claude/skills/marshell-live-check/live-check.ps1 stop -Scratch <path> [-AlsoStop <pid,...>]
   ```
   `stop` refuses (exit 2, nothing stopped) while the tree holds an agent CLI not named in `-AlsoStop`. It stops by PID, leaves first, and reports anything still running. It never deletes the folder. With `-AlsoStop`, call the script with `&` from the PowerShell tool: through `pwsh -File` the list doesn't parse.
4. Check that `~/.claude/settings.json`'s modified time is unchanged, and that `~/.claude/projects/` and `~/.claude/sessions/` gained nothing from the check.
5. Scratch folders are deleted only at the end of the work, by literal absolute path, after showing the user the list and getting an OK. The live checker leaves them, and reports them for the lead.

## The research note

Write `docs/research/<date>-<topic>-live-check.md`:

```markdown
# <Topic> live check (slice <x>)

- Date: <date>, <start> to <end> local time.
- Build: `<branch>` under `pnpm tauri dev` on Windows 11 Pro (<build>).
- Home: a scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR` and `MARSHELL_CLAUDE_SETTINGS`, with CDP on port 9333. <What onboarding was left with.>
- Data: <what was seeded and how, with the command>.
- How it was driven: <evaluate_script calls, CDP keys, emulated forced colors, audits, N screenshots; any desktop input and why>.

## Results

| Check | Result |
| --- | --- |
| <exit criterion, in the plan's words> | Pass. <What was seen, with exact copy in quotes.> |
| Console | Pass: `list_console_messages` shows no CSP violation and no uncaught error. Or each such message, quoted, with its finding. |

## Findings

1. **<One-line finding.>** <What happened, why, and the fix commit with its failing-first test, or "Not fixed.">
```
