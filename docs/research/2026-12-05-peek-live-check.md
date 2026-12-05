# Peek menu live check (issue #325)

- Date: 2026-12-05, about 21:15 to 21:50 local time.
- Build: `fix-peek-menu` at 3175ffe9 under `pnpm tauri dev` on Windows 11 Pro (10.0.26300).
- Home: a scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR` and `MARSHELL_CLAUDE_SETTINGS`, with CDP on port 9333. Onboarding was skipped step by step (no "Allow these changes"), so no config was written.
- Data: two plain `pwsh` terminals, "alpha" and "beta", each printing `peek-<name> line 1..12`, created by a `POST /v1/sessions` fetch from the webview. No agent CLI was started.
- How it was driven: `evaluate_script`, CDP `press_key` and `click`, a dispatched `contextmenu` event, emulated forced colors (not a real high-contrast theme), 2 screenshots. No desktop input.

## Results

| Check | Result |
| --- | --- |
| 1. No hover | Pass. The pointer sat on beta's row (`:hover` listed that option) for 1.8 s; `.peek` was absent. |
| 2. Menu | Pass. Shift+F10 on a focused row opened the "Terminal beta" menu: Rename (F2), Peek (keyshortcut "Space"), Pause, Mute notifications, Close. ArrowDown then Enter opened "Peek: proj · beta" with `peek-beta line 1` to `line 12` and the prompt. A dispatched `contextmenu` on alpha plus a CDP click on Peek opened "Peek: proj · alpha" too. |
| 3. Space | Pass. Space on the focused beta row opened "Peek: proj · beta" (14 lines). |
| 4. Closing | Pass. Esc closed it; focus landed on the terminal's "Terminal input" textarea, as PLAN.md line 288 says ("returns you to your terminal"). A CDP click on the main area closed it; focus was the same textarea (the click itself focuses the terminal, so this does not separate the two). |
| 5. Font | Pass. Terminal `options.fontFamily` (read from the xterm object through the React fiber, since xterm's canvas renderer puts no font in the DOM) was `"JetBrains Mono", monospace` and Peek's computed `font-family` was the same. After Settings, Terminal, font "Atkinson Hyperlegible Mono", the terminal read `"Atkinson Hyperlegible Mono", "JetBrains Mono", monospace` and Peek's computed value matched. Peek's size stayed 12px (terminal 13px). A Windows Terminal font and a profile override were not tried. |
| 6. Colours | Pass. Peek text `oklch(0.922 0 none)`, chroma 0, one plain `<pre>`. Under emulated forced colors the text is white on black with a white border, readable in `peek-forced.png`. |
| Console | Pass. One issue only: "A form field element should have an id or name attribute (count: 3)". No CSP violation, no uncaught error. |

Screenshots (scratch folder `lc-325`): `peek-menu.png` (Peek open from the menu, taken before the forced-colors step), `peek-forced.png`.

## Config safety

SHA-256 before and after, equal: `~/.claude/settings.json` 8c25d8ee95e34d6b2f72c39bba474d96ab2ee88b858d06ffeb7515bfc2fe9b5c (modified time 2026-12-05 10:38:05, unchanged); `~/.codex/config.toml` 2276b32211bb75edb6120304d533c81c4ea283bf45e7c086bd1174043b8a60aa. The newest `~/.claude/projects` and `~/.claude/sessions` entries are unchanged. The Antigravity CLI was 1.5.25 before and after.

## Findings

1. **None.** Not tried: a Windows Terminal font, a profile font override, and a real high-contrast theme.
