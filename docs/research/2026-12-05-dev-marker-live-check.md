# Dev-build scratch marker live check (#307, PR #323)

- Date: 2026-12-05, about 19:50 to 20:10 local time.
- Build: `fix-dev-isolation` at 11ff8f4a (this branch, `research-dev-marker-live-check`, was cut from it) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). The installed Marshell (pid 33112) and the lead session inside it ran throughout and were never touched.
- Home: three runs, CDP on port 9333, one at a time, each with its own folder under the session scratchpad (`lc-marker\r1`, `r2`, `r3`).
  - Run 1: the skill's `live-check.ps1 start`, unchanged.
  - Runs 2 and 3: a launcher kept in the scratchpad (`lc-marker-launch.ps1`; the skill's `start` always sets the homes and, now, the marker). It clears `MARSHELL_TAB_ID`, `MARSHELL_TERMINAL_ID`, `MARSHELL_AGENT`, `MARSHELL_LIVE_CHECK`, `MARSHELL_HOME`, `NO_COLOR`, `WT_SESSION` and `WT_PROFILE_ID` first, so nothing inherited from the installed app's tab can name its home or session. It then sets scratch `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `MARSHELL_CLAUDE_SETTINGS`, `QWEN_HOME`, `COPILOT_HOME`, `MARSHELL_DOWNLOADS` and `MARSHELL_DEFAULT_FOLDER`, plus the two variables below. `USERPROFILE` stays the real one, so Antigravity's targets read `~\.gemini\...` (refused all the same). It writes the skill's `pids.json`, so `tree` and `stop` ran unchanged.
    - Run 2 (`r2`): `MARSHELL_HOME=<scratch>\r2\nomark-home`, no `MARSHELL_LIVE_CHECK`.
    - Run 3 (`r3`): `MARSHELL_LIVE_CHECK=1`, `MARSHELL_HOME=~\.MARSHELL\` (the installed home, spelled that way).
- Data: nothing seeded.
- How it was driven: `take_snapshot`, `click`, `evaluate_script` and `list_console_messages` over the `webview` MCP server. No real mouse or keyboard input, no window focus change. "Allow these changes" was pressed in run 1 only, after reading that every target was under the scratch folder. In runs 2 and 3 it was `disabled` and never pressed; the steps were walked with "Skip: use limited status".
- Real files, before and after (SHA-256, read only; no credential file opened, no `endpoint.json` content read):

| File | Hash | Result |
| --- | --- | --- |
| `~/.claude/settings.json` | 8C25D8EE...FE9B5C (modified 2026-12-05 08:38:05Z) | unchanged, mtime unchanged |
| `~/.codex/config.toml` | 2276B322...8A60AA | unchanged |
| `~/.codex/hooks.json` | 9C9EC61F...2631A | unchanged |
| `~/.gemini/config/hooks.json` | FBA0E2C7...3A5495 | unchanged |
| `~/.marshell/run/endpoint.json` mtime | 2026-12-04 23:47:20.188580Z | unchanged after run 3 (and after runs 1 and 2) |

## Results

| Check | Result |
| --- | --- |
| 1a. `live-check.ps1 start` sets `MARSHELL_LIVE_CHECK=1` and the app has it | Pass. `start` printed `MARSHELL_LIVE_CHECK=1`. The app has no page that shows its environment, so a plain tab it started (`sessions.create` over CDP, `pwsh -NoProfile -Command`, output to a scratch file) wrote `HOME=[...\lc-marker\r1\mh]` and `LC=[1]`: the tab inherits the app's environment, so the app carried both. The core used the scratch home: `r1\mh` held `run`, `snapshots`, `managed.json` and the rest, and `~/.marshell-dev` was not used. |
| 1b. Claude Code's Set up applies into the scratch settings file | Pass. The Consent step read "Add 11 hook entries and a status line in `...\r1\home\Marshell\proj\.claude\settings.local.json`. Add the marshell skill in `...\r1\cc\skills\marshell\SKILL.md`." with the backup in `...\r1\mh\snapshots`. After "Allow these changes" the settings file held 4350 bytes with `hooks` (including SessionStart and PermissionRequest) and `statusLine`, and `cc\skills\marshell\SKILL.md` (3321 bytes) existed. The real hashes are unchanged. |
| 1c. The scratch project sits under the scratch default folder | Pass. The project is `...\r1\home\Marshell\proj`, and `MARSHELL_DEFAULT_FOLDER` printed `...\r1\home\Marshell`. Codex's preview then named `...\r1\cx\hooks.json` and `...\r1\home\.agents\skills\marshell\SKILL.md`, all scratch. |
| 2a. No marker, a scratch-looking home: the app uses `~/.marshell-dev` | Pass. `r2\nomark-home` was created by the launcher and stayed empty (0 entries): no `run\endpoint.json`. `~/.marshell-dev\run\endpoint.json` was rewritten at the start (20:03:37 local). The backup line read "A backup is saved first, in `~\.marshell-dev\snapshots`." |
| 2b. Claude's Set up stops at the preview, Apply disabled | Pass. "Marshell will not edit `...\r2\proj\.claude\settings.local.json`: A dev build only writes configs inside its scratch folders." and the same for `...\r2\cc\skills\marshell\SKILL.md`, though both are scratch paths. "Allow these changes" was `disabled: true`. Never pressed. The scratch settings file still read `{}`. |
| 2c. Codex's the same | Pass. The same sentence for `...\r2\cx\hooks.json` and `~\.agents\skills\marshell\SKILL.md`; Apply disabled; `r2\cx` stayed empty. |
| 3a. Marker with the installed home: the app uses `~/.marshell-dev` | Pass. With `MARSHELL_LIVE_CHECK=1` and `MARSHELL_HOME=~\.MARSHELL\`, `~/.marshell/run/endpoint.json` kept its mtime (2026-12-04 23:47:20.188580Z), checked before the app was up, after it answered on CDP, and after the stop. `~/.marshell-dev/run/endpoint.json` was rewritten (20:08:14 local). The backup line read `~\.marshell-dev\snapshots`. `~/.marshell`'s top-level entries and their mtimes are as before, except the ones in the note below. |
| 3b. Its Set up refuses as in item 2 | Pass. Claude: "Marshell will not edit `...\r3\proj\.claude\settings.local.json`: A dev build only writes configs inside its scratch folders." (and the skill file); Codex: the same for `...\r3\cx\hooks.json` and `~\.agents\skills\marshell\SKILL.md`. Apply disabled both times and never pressed; `r3` scratch settings still `{}`, `cx` and `cc` empty. |
| Console | Pass, with a note. Run 1: one "Failed to load resource: 404" and the "form field should have an id or name attribute" issue (both seen in the earlier check), and one 422 that was my own first `sessions.create` call missing `cols`. Runs 2 and 3: no console messages. No CSP violation, no uncaught error. |

Note on `~/.marshell` entries that did change during the window: `history` (18:08:33Z, an `archive\claude\9e6e1e40-...` import and `import.json`), `layout.json`/`.bak` and `projects.json` (18:01Z). The installed app writes these as the lead's sessions run (the archived transcript is this very agent session's id, written 14 seconds after run 3's dev app came up); the dev runs wrote nothing to `~/.marshell` that the endpoint file, the `snapshots` folder (23:47:28Z, unchanged) or `~/.marshell-dev`'s own history (16:22Z, unchanged) would show.

## Processes

- Run 1: root pid 90076 (22 processes, `marshell-app.exe` 86932), stopped with `live-check.ps1 stop`.
- Run 2: root pid 57656 (22 processes), stopped the same way.
- Run 3: root pid 25880 (22 processes, `marshell-app.exe` 40196), stopped the same way, straight after the Set up check.
- Each tree held no agent CLI (only `marshell-app.exe`, WebView2 children, `pwsh.exe` and `OpenConsole.exe`). The installed `marshell-app.exe` (pid 33112) is the only one left. `tree` was read before each stop.
- `agy --version` read 1.5.24 before run 1 and 1.5.25 after run 3; the app's own detection already showed 1.5.25 at run 1's first screen, so the install moved between my first reading and the app's. No `agy` turn was run by this check.
- Scratch folders left for the lead to delete: `...\scratchpad\lc-marker\r1`, `r2`, `r3`, and the launcher `...\scratchpad\lc-marker-launch.ps1`.

## Findings

1. **None against the fix.** All three criteria pass: the marker is what opens scratch mode, a scratch-looking `MARSHELL_HOME` without it is ignored, and the marker beside the installed home is ignored too, with the refusal text the owner ruled.
2. **The app has no page that shows its environment**, so criterion 1a was proved through a tab's inherited environment and the home's contents. Not a bug.
3. **A cargo lock wait.** Run 3 waited about 4 minutes on another agent's `cargo test --workspace` before the app started; the installed home was never at risk during the wait.
