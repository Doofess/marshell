# UI batch recheck (#313, #317)

- Date: 2026-12-05, about 21:15 to 22:05 local time.
- Build: `research-ui-batch-recheck` at `fix-ui-batch` 256f5bd2, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). Window about 1200 x 780.
- Home: scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `MARSHELL_CLAUDE_SETTINGS` and `USERPROFILE` from `live-check.ps1 start` (`MARSHELL_LIVE_CHECK=1`), CDP on port 9333. Scratch folder `lc-ui-re` in the session scratchpad. Onboarding was left by CDP clicks on "Skip: use limited status"; nothing was installed.
- Data: a Command Prompt tab with no agent in the scratch `proj` folder; two Claude Code fixture transcripts (`basic.jsonl`, `commands.jsonl`) copied into the scratch `cc\projects\C--lc-proj`, read by History after one `restart` (the start-up import).
- How it was driven: `evaluate_script` (computed styles, DOM, `document.getAnimations()`), CDP keys, `emulate` for `forced-colors: active`, `prefers-reduced-motion: reduce` and viewports (emulated, not a real high-contrast theme or window resize). No screenshot used as evidence, no desktop input. The CDP `Browser.setWindowBounds` was not used; viewports were emulated.
- Hashes (`~/.claude/settings.json` and `~/.codex/config.toml`), before and after, identical: `8c25d8ee95e34d6b2f72c39bba474d96ab2ee88b858d06ffeb7515bfc2fe9b5c` and `2276b32211bb75edb6120304d533c81c4ea283bf45e7c086bd1174043b8a60aa`. `~/.claude/settings.json` modified time 10:38:05 unchanged; `~/.claude/projects` and `sessions` gained nothing; Antigravity CLI stayed 1.5.25.

## Results

| Check | Result |
| --- | --- |
| #313 palette active row, normal colours | Pass. `[aria-activedescendant]` row: border-inline-start 0, no `::before`/`::after`, fill (inset shadow `oklch(0.922 0 0 / 0.07)`), text `oklch(0.922 0 0)` (`--text-1`, as every palette row). |
| #313 palette, forced colours | Pass. Active row `2px solid rgb(26, 235, 255)` (emulated Highlight), border-inline-start 0; the others `3px none`. |
| #313 launcher active row (shell, agent, mode lists) | Pass. Active row: `bg oklch(0.922 0 0 / 0.07)`, weight 600, color `--text-1`, others 400 and `--text-2`; border-inline-start 0, no pseudo-elements. Folder list's active row ("Browse…"): same fill, no bar. |
| #313 launcher, forced colours | Pass. Shell, agent and mode active rows `2px solid rgb(26, 235, 255)`, weight 600; the others `1px solid`. |
| #313 onboarding current step | Pass. `.onboarding__segment[aria-current=step]`: border 0, no pseudo-elements, bg `oklch(0.922 0 0 / 0.14)` with inset fill, `--text-1`. Forced colours: `2px solid rgb(26, 235, 255)`; the others `3px none`, no bar. |
| #313 History selected row | Pass. `.history__row[aria-selected=true]`: bg `oklch(0.922 0 0 / 0.07)`, border-inline-start 0, no pseudo-elements. Forced colours: `2px solid rgb(26, 235, 255)`; the other row `3px none`. |
| #313 review sheet selected file | Not reached live: needs a task with a worktree and a diff, which this scratch run lacked. Source: `git diff 39dd89cc 256f5bd2 -- ReviewSheet.css` removes both `border-inline-start` lines and adds `color: var(--text-1)`. |
| #313 kept marks: sidebar terminal | Pass. Selected row has `.session-row__bar` 3 x 16 and `.session-row__stripe` 3 x 56 (`oklch(0.65 0.03 250)`); forced colours: row outline `2px solid rgb(26, 235, 255)`, bar and stripe present (their colour is forced to `rgb(0, 0, 0)`). |
| #313 kept marks: `.turn__prompt` | Pass. `border-inline-start: 3px solid oklch(0.8 0.045 75)`; forced colours `3px solid rgb(255, 255, 255)`. |
| #317 type-ahead | Pass. Shell menu: `c` moved `aria-activedescendant` from `-shell-0` to `-shell-2` and the fill and weight 600 to "Command Prompt" (chip became "Shell: Command Prompt"). Agent menu: `q` moved it from `-agent-1` to `-agent-4` ("Qwen"). |
| #317 focus after a pick with Enter | Pass. After Enter on the shell, agent and folder menus the menu closed and `document.activeElement` was the chip (`aria-label` "Shell: Command Prompt", "Agent: none", the folder chip). |
| #317 placement, short window | Pass for the real range, with a note. The window's `minHeight` is 480. At 480, 400 and 780 (emulated viewports) the agents menu (216 px, 7 rows) opened downward (`data-side="down"`), menu bottom 328 px, inside the window. At 300 px (below the minimum) the `.launcher` box stays 480 px (`min-block-size: 480px`), so the menu's bottom is 328 px, 28 px below the viewport, with `--menu-room: 360px`: not capped. A 300 px window cannot occur. |
| #317 placement, room above | Pass. At a 1200 px viewport the chip sat at 256 to 284 and the menu opened upward, 68 to 284 (`--menu-room: 276px`, no `data-side`). |
| #317 reduced motion | Pass. With `prefers-reduced-motion: reduce`: menu and rows `animation-name: none`, row opacity 1; Escape removed the menu in the next evaluation. Only the unrelated `sidebar-edges` animation ran. |
| Console | Pass. `list_console_messages` (error, warn) shows nothing. |

## Findings

1. **The agents menu opens downward at 780 px too, not upward.** At this window's height the chip row is near the top, so the roomier side is below. Upward shows only where the dialog sits lower (the 1200 px viewport). This is what `menuPlacement` rules, noted only so the old "opens upward" wording is not read as the default.
2. **Below the 480 px minimum, the menu leaves the window** because the launcher's room is measured in its own 480 px box. Not reachable in the app; not fixed.
3. **Launcher folder list's active row** ("Browse…") has weight 400 where the other lists' active row has 600. One row only, so no contrast was seen; mentioned for the owner's eye.
4. **Review sheet's selected file was not exercised live.**
