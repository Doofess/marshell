# Doctor last report live check (#309)

- Date: 2026-12-05, 20:29 to 20:45 local time.
- Build: `worktree-agent-a86dad2acc2128a6a` (fast-forwarded to `worktree-agent-a4daac5cee35d3764` at cc9a84a5, merged with `main` 39dd89cc) under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `COPILOT_HOME`, `USERPROFILE` and `MARSHELL_CLAUDE_SETTINGS` (`live-check.ps1 start`, so `MARSHELL_LIVE_CHECK=1`), CDP on port 9333. Onboarding was left by choosing "Skip: use limited status" on every CLI, so no hooks were installed. The scratch folder was `lc-309` under the session scratchpad; the onboarding's paths all showed it.
- Data: a real run reads little in a scratch home and ends in about 150 ms, so a run was made slow with generated Claude transcripts: `node gen309.mjs <scratch cc\projects> <label> 5000 400` (5000 files of 400 tool-use lines, about 360 MB each batch) written just before each test. The usage scan reads only what is new, so each test used a fresh batch; a run then took about 30 s (the same cost the issue saw on the real folders).
- How it was driven: `evaluate_script` imported the app's own API modules (`/src/lib/api/client.ts`, `doctor.ts`, `events.ts`), so no token was read by hand. A recorder in the page opened an `EventSocket` and logged every `doctor` summary frame (`running`, `checked_at_ms`) and every non-GET `/v1/doctor/*` request with its status. One run is one `running: true` frame and one `running: false` frame, with `checked_at_ms` moving once. Clicks and the snapshot went through CDP. No real input, no window brought forward, no screenshot. Files for the change tests were written with the shell into the scratch folder.

## Results

| Check | Result |
| --- | --- |
| 1. Opening the Doctor shows the last report at once, with its time | Pass. With a slow run going, opening gave "Checked 38 s ago", "Checking Claude Code, Codex, Antigravity, Qwen Code and Copilot CLI…" and the 10 rows below ("Claude Code deletes transcripts after 30 days", "Hooks aren't set up for Claude Code." and the rest), not an empty page. The "Fix", "Run again" buttons were hidden while the check ran and the rows' checkboxes were disabled. The run ended 30 s later, and the page then showed "Checked 36 s ago" with its buttons back. |
| 2. Opening it during a run joins that run | Pass. Opening the page sent two `POST /v1/doctor/run` (202 each), and I sent two more 15 s into the run (202 each): four requests in all, and the log has one `running: true` frame (389 ms) and one `running: false` frame (30020 ms), `checked_at_ms` moved once. No second run. The page's "Run again" button is hidden while a check runs, so the repeat was sent through `runDoctor`. |
| 3. Apply or Undo of a fix starts one run | Pass. Apply of "Copilot CLI's MCP server scratch-srv can't start" (a scratch `home\.copilot\settings.json`, which got `disabledMcpServers: ["scratch-srv"]`) with a fresh batch waiting: `POST /v1/doctor/fix/apply` 200, then one `running: true` and one `running: false` (30.9 s), and 15 s more with no further frame. Undo with a fresh batch: `POST /v1/doctor/undo` 200 and the page's own `POST /v1/doctor/run` 202, one `running: true` (37 ms) and one `running: false` (31.6 s), 15 s more with none. The file is back to its state before Apply, and the issue is back ("1 issue · 1 can be fixed"). |
| 4a. A changed watched CLI config makes a fresh run follow | Pass. Run started, 2 s in, the scratch `cx\config.toml` was written (a Codex CLI config), then a second `POST /v1/doctor/run` at 1971 ms: first run ended at 29647 ms with `running` still true (a second frame with a newer `checked_at_ms`), and the second ended at 30321 ms. Two runs. |
| 4b. A changed MCP config does the same | Pass. Same steps with the scratch `home\.copilot\mcp-config.json` (a server `scratch-srv` whose command doesn't exist), second POST at 1803 ms: first run ended at 30631 ms still `running: true`, second at 31614 ms. Two runs, and the new report lists "Copilot CLI's MCP server scratch-srv can't start" under Broken. |
| 4c. An unchanged file doesn't | Pass. Control with no write: POST at 17 ms and again at 2024 ms, one `running: true` and one `running: false` (30005 ms), 30 s more with none. One run. |
| 5. No `\\wsl` path is touched | Not shown. The scratch `managed.json` holds no entries (`"entries": []`) and no distro was started, so the stamp code has no WSL file to skip; the run tree, `marshell.log` and both dev logs hold no `wsl.exe`. Two `wsl.exe` and two `wslhost.exe` were running on the PC but not under this tree. Per the owner's rule WSL was not started, so the skip stays covered by the unit tests (`6bbdec3f`), not by this check. |
| Real files | Pass. SHA-256 before and after are the same (see below). |
| Console | Pass: `list_console_messages` shows only Vite's two debug lines, the React DevTools line and Chromium's "A form field element should have an id or name attribute" issue (count 2). No CSP violation, no uncaught error. |

Hashes of the real files, before and after (and their modified times, unchanged):

| File | SHA-256 |
| --- | --- |
| `~/.claude/settings.json` | `8C25D8EE95E34D6B2F72C39BBA474D96AB2EE88B858D06FFEB7515BFC2FE9B5C` |
| `~/.codex/config.toml` | `2276B32211BB75EDB6120304D533C81C4EA283BF45E7C086BD1174043B8A60AA` |
| `~/.codex/hooks.json` | `9C9EC61F0E14A3402268AB7B639AD6B1B4CC5A1ECCC1CF34A508BE5BE2F2631A` |

The newest entries of `~/.claude/projects/` and `~/.claude/sessions/` did not change, no credential file was opened, and `agy --version` was 1.5.25 before and after.

## Findings

1. **"Fix N issues" gives no sign while the plan is made, and the plan waits for the usage scan.** With a fresh batch of unread transcripts, `POST /v1/doctor/fix` answered after 68 s (it reads the same facts a run does, so it pays the scan), and my first three clicks on "Fix 1 issue" did nothing visible meanwhile; each queued its own plan request. With nothing new to scan it is quick. Not fixed; not one of #309's criteria. The scan's speed is tracked in the Adapters ticket.
2. **After Apply the page keeps the old report's time.** The page showed "Checked 2 min ago" and "1 issue · all fixed" 45 s after the run that followed Apply ended, while `GET /v1/doctor/report` was 52 s old and no longer listed the issue. It reads as the fixed rows staying on screen until the next open; after Undo the page did load the new report ("Checked 46 s ago"). Not fixed; the lead may want to ask the owner whether that is wanted.
   - 2026-12-05: fixed since in af3bf5b6: after a fix the page takes the time of the run that follows it.
3. **Run again can't be pressed while a check runs**, so "Run again doesn't queue a second run" is held by the hidden button on the page and by the core's join for any other caller (criterion 2's API repeat).
   - 2026-12-05: changed since in 33538984: Run again now stays in place while a check runs, marked unavailable (`aria-disabled`), so its focus isn't lost; the core's join still holds the repeat.

Left to the owner: nothing in these criteria needed real input.

Processes: `live-check.ps1` root PID 41648, stopped with its 21 children (22 PIDs, all gone). The scratch folder `lc-309` is left for the lead to delete.
