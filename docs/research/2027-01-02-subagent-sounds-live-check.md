# Live check: the subagent sounds of #472 (#813, #814)

- **Date:** 2027-01-02, times local.
- **Build:** `fix-subagent-sounds-472` at `1cb88e42`, dev app.
- **Harnesses:** Claude Code 2.1.358 (Haiku 5.5, low), Codex CLI 0.180.0 (GPT-6 Luna, low), Antigravity 1.6.7 (Gemini Helium, low).
- **Home:** `C:\dev\livecheck-scratch\lc-472-1`. Claude Code and Codex used the earlier test homes, whose `settings.json`, `hooks.json` and `config.toml` were put back afterwards; their session history keeps this check's sessions.
- **How driven:** CDP, the window never brought to the front. `document.hasFocus` stubbed to false. Banners counted in Windows' notification history. The row read from `data-status`, `data-pulse`, `data-unread` and its label.
- **Sounds:** none can be heard here, and neither the app log nor a request shows one. A banner and its sound come from the same notify request, so "no banner" is read as "no sound".

## Results

Every tab below was off screen for more than 30 s unless said. "Done, unread, pulse" is the row.

| # | Check | Result | What was seen |
| --- | --- | --- | --- |
| 1 | Claude Code, a plain typed turn | Pass | Done, unread, pulse; 1 banner |
| 2 | One background subagent | Pass | "Waiting for Subagents", then Done · got, unread, pulse; 0 banners |
| 2 | Two at once | Pass | the same; 0 banners |
| 2 | One after the other | Pass | the same, unread only once Done; 0 banners |
| 3 | Background shell command | Pass | the typed turn's Done: 1 banner; the woken turn's: 0, row Done, unread, pulse |
| 4 | Typed turn after a woken one | Pass | Done, unread, pulse; 1 banner |
| 4 | Message typed while a woken turn runs | Pass | 1 banner, two runs. Claude Code moved the foreground `sleep` to the background and ended the turn at once, about 2 s after the tab left the screen |
| 5 | Subagent asks for permission | Pass | "Wants to Run Bash · 1 subagent", needs you, unread, pulse; 1 banner, and its reminder at 60 s; the woken Done after the yes: 0 |
| 6 | A person's Done and a woken one within 3 s | Pass | 0.7 s apart, both rows Done, unread, pulse; 1 banner, naming only the person's tab. Only the person's-first order was run |
| 7 | Antigravity, subagent working after the parent's `Stop` | **Fail in 1 of 2 runs** | Run 2: "Waiting for Subagents", Done once, 0 banners. Run 1: Done twice (finding 2) |
| 7 | Command left running (`ping -n 900`) | Pass | Done, unread, pulse, 1 banner; the next turn the same. `Stop` had `fullyIdle:false` |
| 8 | Codex CLI, a plain turn | Pass | Done · ok, unread, pulse; 1 banner. The command needed approval (1 banner and its reminder), and the Done came 21 s after the tab left the screen again |
| 9 | Settings > Notifications | Pass | no "Subagent done" in dark, light or forced colors (emulated, not a Windows contrast theme); reached and used by keyboard alone |
| | Console | Pass | no CSP message. One "form field needs an id or name" issue in both app runs; one 404 in the second, its address not found |

A folder-trust or hooks-review wait also tells its own "needs you" banner.

## Findings

1. **Antigravity, a refused subagent leaves the parent's Done untold (recording A).** With a `ping` left running, the parent had ended its turn and its subagent asked for permission. After the No the subagent sent no hook event at all (no `Stop`) and the parent was not woken. The row stayed "Waiting for Subagents" for more than 1.5 minutes, until the next prompt: no Done, no Done banner. `docs/PLAN.md` says the parent's Done is counted and told once after a no. Where the parent was still working at the No, its `Stop` gave Done at once with 1 banner, and the row stayed Done.
2. **Antigravity, Done shows twice when a subagent ends its turn while its own long command runs.** Antigravity put the subagent's `ping -n 50` in the background. The subagent's `Stop` (`fullyIdle:false`) was followed 30 s later by Done while the command still ran, then "Thinking" 10 s after that and Done again. No banner either time. It may follow from "waits for a subagent alone".
3. **Claude Code, a woken turn that asks a question stays silent (recording B).** The events after the answer keep the woken turn's `prompt_id`. Its Done: row Done, unread, pulse, no banner. The only banner was the question's. This is what the review of PR #815 expected. A plan was not tried.

Scrubbed bodies for fixtures are in the scratch folder's `fixtures\`: `Stop-command-left-running.json`, `A-refused-subagent.json`, `B-woken-question.json`. Screenshots of the settings page: `settings-notifications-{dark,light,forced}.png`.

## Second check

- **Build:** `fix-subagent-sounds-472` at `6e4c9fcb`, 04:11 to 04:26.
- **Home:** a new scratch folder, `C:\dev\livecheck-scratch\lc-472-2`, since `restart` copies no Antigravity sign-in. Claude Code ran in the earlier test home, with StackADE's hooks passed by `--settings` from the scratch file, so that home's settings were not changed. Codex CLI was not run.
- **How driven:** as above.

| # | Check | Result | What was seen |
| --- | --- | --- | --- |
| 1 | Recording A, No (two tries) | Row pass; **Done told 1 of 2 times** | Row Done, unread, pulse, and stayed so. It said Done at once at the No, not about 30 s later (36 s and 13 s after the parent's `Stop`). Try 1: 1 Done banner. Try 2: none (finding 4) |
| 1 | The same, Yes, command of about 45 s (one try) | Recorded | "Working", then Done 30 s after the subagent's own `Stop` while its command still ran, "Working" 3 s later, Done again 6 s after that. 1 banner, for the permission; **0 for either Done**, the tab off screen 39 s at the first (finding 5) |
| 2 | Recording B, a woken turn with a question | Pass | Done · got, unread, pulse; 1 banner for the question, 1 for the Done |
| 3 | Woken turn, Esc, then `! sleep 10` | Pass | Idle after the Esc, then Done, unread, pulse; 1 banner. The tab had left the screen only 10 s before |
| 4 | One background subagent, Claude Code | Pass | Done · got, unread, pulse; 0 banners |
| 4 | One background subagent, Antigravity | Pass | Done once, unread, pulse; 0 banners, with the `ping` still running |
| | Console | Pass | only the "form field needs an id or name" issue |

4. **Antigravity, the parent's Done after a No is not always told.** In try 2 the subagent asked 1 s after the parent's `Stop`, and the No came 12 s after that. The row went "Working", then Done within 25 ms, and no Done banner followed. `docs/PLAN.md` says the parent's Done is "counted and told once", 30 seconds after the answer. In try 1, with the No 36 s after the `Stop`, it was told once, also at once. The cause was not looked for.
5. **Antigravity, after a Yes no Done is told.** Antigravity put the subagent's allowed command in the background and the subagent sent its `Stop` 10 s later, so finding 2 showed again: Done, "Working", Done. Neither Done had a banner, so the person who allowed the command was not told the work ended.

Finding 1 is fixed: the row no longer stays on "Waiting for Subagents". The events of the run, scrubbed, are in `C:\dev\livecheck-scratch\lc-472-2\fixtures\A-yes-and-no.json`.
