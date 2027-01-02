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
