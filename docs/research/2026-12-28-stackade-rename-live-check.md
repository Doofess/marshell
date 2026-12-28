# StackADE rename live check (spec #722, tickets #729 to #734)

- Date: 2026-12-28, 03:30 to 03:50 local time.
- Build: `rename-stackade` at 69efa0bc under `pnpm tauri dev` on Windows 11 Pro (26300).
- Home: scratch `STACKADE_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `USERPROFILE` and `STACKADE_CLAUDE_SETTINGS`, two scratch folders (`lc-722-1`, `lc-722-2`), with CDP on port 9333. Onboarding was walked with the consents for Claude Code, Codex CLI and Antigravity.
- Data: all made up. Three transcripts written into the scratch `CLAUDE_CONFIG_DIR` (two reported through `stackade-hook.exe` by a stand-in, one found by the outside import), and a cookie with `Max-Age` set by a localhost page opened in the side pane.
- How it was driven: `evaluate_script` calls, CDP keys and clicks, emulated colour schemes and forced colors. No desktop input.

## Results

| Check | Result |
| --- | --- |
| Name on screen | Pass. Title "StackADE" and "<tab> — StackADE". The wordmark renders in dark, light, and forced colors dark and light, at the sidebar's default and narrowest widths; the rail shows the mark alone. The menu button reads "StackADE menu". Onboarding, all 15 Settings sections, History, Instructions, Departures, the command palette and the three side panels: a search of rendered text and accessible names found no "marshell", "Stackade" or "an StackADE". The app has no About screen. |
| A tab's environment, PowerShell 7, Windows PowerShell, cmd, Git Bash | Pass. Clean start, the `STACKADE_*` variables present, `stade` runs by its bare name (`stade list`, `stade --help`), "marshell" and "stackade" are not commands. Prompt marks, the folder following `cd`, the running program's name ("ping") and exit code 7 (cmd reports no exit code). |
| A tab's environment, WSL (Ubuntu) | Pass for shell integration: marks, folder, exit code 7. No program name for `sleep`, and `stade` is not found there (see Findings). |
| `stade` against the running app | Pass. `list`, `new` with a plain shell, `focus`, and `open` with a localhost address and a file, both shown in the side pane as "Opened with stade open". |
| The scratch home | Pass. No file name, and no content outside the browser profile, carries "marshell" or "mshl". |
| Hooks | Pass, with a stand-in for the harness. Claude Code (11 hook entries and the status line), Codex CLI and Antigravity each got `stackade-hook` with `--tag stade1` and the `stackade` skill. The stand-in's events moved a tab's row through Working, Needs you and Done. |
| The data move | Pass. See below. |
| Console | Pass: no CSP violation and no error from the app. The messages seen are in Findings. |

### The data move

A home made by the app was copied, its records' `"client"` set to "marshell" as #730 describes, and moved with the exported `main` of `scripts/move-home/move-home.mjs` (scratch `--from`, `--to` and `--user-home`, an empty process list). The move ran twice from the same old home, the second time into a path other than the one the data was made at. The dry run wrote nothing, and the old home was byte for byte unchanged after the real run.

On the new home, both times: the conversations with their names, the pin and the tags, the saved tabs, the changed setting (text size Large), and search finding the made-up word of each conversation. The restored page's first request to the localhost server carried the cookie set before the move, so the side pane's cookies survive the move, at a new path too.

The script reported that the old index disagreed with two records. That comes from how the old home was faked (only the records were rewritten), not from the script.

## Findings

No fault of the rename was found.

1. **`stade` is not found in a WSL tab.** `WSLENV` there hands the distro `STACKADE_NONCE` and no `PATH` entry. Not compared with a build from before the rename, so not shown to be old behaviour.
2. **The five "MARSHELL_*" variables the live-check script sets are not the only ones a tab can see.** A tab also showed "MARSHELL_AGENT", "MARSHELL_TAB_GENERATION", "MARSHELL_TAB_ID" and "MARSHELL_TERMINAL_ID", inherited from the installed app's tab this check was started in (#722). StackADE passes them on.
3. **Console messages, none a fault:** a form-field "id or name" issue; one WebSocket warning when the check closed a tab before its socket opened; a 404 for the dev server's `/favicon.ico`; and 404s from `/tree` while the check's own stand-in had reported a relative folder.

## Not checked

- The tray, notifications, the window frame, and anything needing real input. `stade focus` was run as asked; whether it raised the window was not observed.
- The `stackade://` link, which writes the real registry.
- The installer, which the pull request's dry run builds.
- `stade uninstall --yes`.
- A real harness turn: no sign-in was used.

## Real homes

`~/.claude/settings.json` kept its modified time, `~/.claude/projects` gained no folder for the scratch paths, `~/.stackade` and `~/.stackade-dev` do not exist, and `agy --version` stayed 1.6.4.
