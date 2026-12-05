# Dev-build allow-list live check (#221, #307, #310)

- Date: 2026-12-05, about 17:50 to 18:25 local time.
- Build: `fix-dev-isolation` at 139c1037 under `pnpm tauri dev` on Windows 11 Pro (10.0.26300), run from a checkout of that commit, while the installed Marshell (pid 33112, started 01:47) and the lead session inside it kept running. The installed app was never touched.
- Home: two runs, CDP on port 9333, each with its own folder under the session scratchpad (`lc-allow\r1`, `lc-allow\r2`).
  - Run 1: the skill's `live-check.ps1 start`, every home scratch (`MARSHELL_HOME`, `MARSHELL_DEFAULT_FOLDER` = `home\Marshell`, `CLAUDE_CONFIG_DIR`, `MARSHELL_CLAUDE_SETTINGS` = `proj\.claude\settings.local.json`, `CODEX_HOME`, `COPILOT_HOME`, `QWEN_HOME`, `USERPROFILE` = `home`).
  - Run 2: a small launcher kept in the scratchpad (the skill's `start` always sets the homes), with `MARSHELL_HOME`, `MARSHELL_DEFAULT_FOLDER`, `MARSHELL_CLAUDE_SETTINGS`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`, `QWEN_HOME` and the `MARSHELL_TAB_ID`/`MARSHELL_TERMINAL_ID` pair cleared. It writes the skill's `pids.json`, so `tree` and `stop` ran unchanged.
- Data: nothing seeded. Run 1 made two plain shell tabs through `sessions.create` over CDP, one in `r1\proj` (outside every root apart from `proj\.claude`) and one in `r1\home\Marshell\inproj` (under `MARSHELL_DEFAULT_FOLDER`).
- How it was driven: `evaluate_script`, `take_snapshot`, `click`, `fill`, `type_text`, one screenshot and `list_console_messages` over the `webview` MCP server. No real mouse or keyboard input, no window focus change. "Allow these changes" and "Apply" were pressed in run 1 only, after reading that every target was under the scratch folder. In run 2 it was never pressed (it was disabled); the agents were walked with "Skip".
- Real files, before and after (SHA-256, read only; no credential file opened):

| File | Hash | Result |
| --- | --- | --- |
| `~/.claude/settings.json` | 8C25D8EE...FE9B5C (modified 2026-12-05 08:38:05Z) | unchanged, mtime unchanged |
| `~/.codex/config.toml` | 2276B322...8A60AA | unchanged |
| `~/.codex/hooks.json` | 9C9EC61F...2631A | unchanged |
| `~/.gemini/config/hooks.json` | FBA0E2C7...3A5495 | unchanged |
| `HKCU\Software\Classes\marshell` | absent | absent (`reg export` fails with "unable to find the specified registry key") |

## Results

| Check | Result |
| --- | --- |
| Run 1.1: Claude Code's Set up previews into the scratch settings file and Apply lands there | Pass. The Consent step read "Add 11 hook entries and a status line in `...\r1\proj\.claude\settings.local.json`. Add the marshell skill in `...\r1\cc\skills\marshell\SKILL.md`." After "Allow these changes" the scratch settings file (4338 bytes) held the hooks SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, Notification, Stop, StopFailure, SubagentStart, SubagentStop, SessionEnd and PermissionRequest, and `cc\skills\marshell\SKILL.md` existed. The hashes above are unchanged. |
| Run 1.2: Codex's Set up applies into the scratch `CODEX_HOME` | Pass. The preview read "Add 8 hook entries in `...\r1\cx\hooks.json`. Add the marshell skill in `...\r1\home\.agents\skills\marshell\SKILL.md`." After Apply, `cx\hooks.json` (2628 bytes) held SessionStart, UserPromptSubmit, PreToolUse, PostToolUse, Stop, Interrupt, SessionEnd and PermissionRequest, and the skill file existed under the scratch profile. |
| Run 1, the other three agents | Pass. Antigravity (`home\.gemini\config\hooks.json`, `antigravity-cli\settings.json`, skill), Qwen (`home\.qwen\settings.json`, skill) and Copilot (`home\.copilot\hooks\marshell.json`, `settings.json`, skill) all previewed under the scratch profile with no refusal, and applied there. Not in the brief, but Apply was the only way to finish onboarding and every target was scratch. |
| Run 1.3: a project outside the roots is refused, with the new text | Pass, by the Instructions page rather than an `AGENTS.md` write (see finding 1). In project `proj` (`r1\proj`) a new project doc `lcdoc` was saved: the page showed "A dev build only writes configs inside its scratch folders." (HTTP 422 on the save, the one console error), and nothing was created in `r1\proj` apart from the seeded `.claude`. The doc's source would have gone to `proj\.marshell\instructions\lcdoc.md`. |
| Run 1.4: a project under `MARSHELL_DEFAULT_FOLDER` can be written | Pass. The same doc saved in `inproj` ("Saved lcdoc."), creating `home\Marshell\inproj\.marshell\instructions\lcdoc.md` (86 bytes). Review then previewed `.github\instructions\marshell-lcdoc.instructions.md` and `.codex\config.toml` (a `developer_instructions` block) under `inproj`, and Apply wrote both (115 and 186 bytes). |
| Run 2: Claude Code's Set up stops at the preview with the new text, Apply disabled | Pass. "Marshell will not edit ~\.claude\settings.json: A dev build only writes configs inside its scratch folders." and the same for `~\.claude\skills\marshell\SKILL.md`. "Allow these changes" was `disabled: true`. Never pressed. |
| Run 2: Codex the same | Pass. The same sentence for `~\.codex\hooks.json` and `~\.agents\skills\marshell\SKILL.md`; Apply disabled. |
| Run 2, the other three agents | Pass. Antigravity (`~\.gemini\config\hooks.json`, skill), Qwen (`~\.qwen\settings.json`, skill) and Copilot (`~\.copilot\hooks\marshell.json`, skill) all show the same sentence, Apply disabled each time. |
| Real files unchanged | Pass. All four hashes equal before and after both runs; the registry key stays absent. |
| `~/.marshell` gained nothing | Pass on entries. Its top-level entries are the same set (agents, bin, browser-profile, doctor, drafts, gh, git-sandbox, history, logs, run, shell, snapshots, and the files) and `run/endpoint.json` has its old mtime (2026-12-04 23:47:20Z); its content was not read. The `history` and `logs` folders show newer mtimes (16:22Z and 16:14Z), which the installed Marshell, running throughout, accounts for; the dev runs used `r1\mh` and `~/.marshell-dev`. |
| `~/.marshell-dev` (run 2) | As the owner ruled for a plain dev run, it is used and nothing in it was written by Apply: `bin`, `doctor`, `history` and `run` have new mtimes (about 18:22 local), and there is no `snapshots` folder. The folder predates this check (made by the earlier live check). |
| Console | Pass, with a note. Run 1 and run 2 each show one "Failed to load resource: 404" and the "form field should have an id or name attribute" issue; run 1 shows one more error, the 422 above, which is the refusal. No CSP violation, no uncaught error. The 404 was not traced. |
| Processes | Run 1: root pid 76672 (tree of 26), run 2: root pid 46664 (tree of 22). Both trees held no agent CLI and were stopped by PID with `live-check.ps1 stop`. The installed `marshell-app.exe` (pid 33112) is the only one left. `agy --version` reads 1.5.24 before and after. |

## Findings

1. **The Instructions page doesn't write an `AGENTS.md`, so criterion 3 ran through the project doc.** Saving a project doc writes its source into `<project>\.marshell\instructions\`, and Review writes per-CLI copies (for Codex a `developer_instructions` block in `.codex\config.toml`, for Copilot `.github\instructions\...`). The refusal fired on the save, before any copy. A literal `AGENTS.md` write was not offered anywhere I drove, so the fence was not shown refusing that file name. Not a bug; a note for whoever writes the next check.
2. **`live-check.ps1 start` can't leave the homes unset**, as the earlier note found, so run 2 needed a launcher again. Not fixed.
3. **The 404 "Failed to load resource" in the console** appears in both runs, with no URL in the message. Not traced.
