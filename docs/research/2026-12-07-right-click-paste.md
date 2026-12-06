# Right-click paste in harness terminals (dogfood #370)

Date: 2026-12-07. Question: which layer pastes on right-click in a Claude Code terminal inside Marshell, what turns it off, whether Codex CLI and Antigravity do the same, and what Marshell could do without editing a harness's config.

## Answer first

1. **The paste is Claude Code's, not xterm.js's and not Marshell's** (inferred, see the caveat). xterm.js 6 never pastes on right-click. With mouse reporting on it forwards the right button to the program, and Claude Code's changelog says Claude Code itself does "right-click paste" (v2.1.287 and earlier fixes). Marshell's terminal has no `contextmenu` or right-button code today.
2. **Claude Code has no documented setting for it.** I found no `settings.json` key, `/config` option or environment variable named for right-click paste, in the docs, the changelog, or the installed binary (2.1.337). The only switches that touch it are mouse capture as a whole: `CLAUDE_CODE_DISABLE_MOUSE=1` (documented). `CLAUDE_CODE_DISABLE_MOUSE_CLICKS=1` is documented as leaving right-click paste working, so it is not the switch. The issue's premise ("a setting that makes a right-click paste") is **not confirmed**; the owner may be thinking of Codex's key (3 below).
3. **Codex CLI has one: `tui.right_click_paste` in `~/.codex/config.toml`, values `auto` (default), `on`, `off`.** Added in PR 48118, merged 2026-09-25, listed in release 0.158.0. The key is compiled into the installed 0.174.0 binary. **Antigravity CLI:** no right-click paste and no setting found.
4. **Marshell's cheapest fix needs no harness config:** a capture-phase `mousedown` listener for `button === 2` on the terminal's container that calls `stopPropagation()`, so xterm.js never reports the right button. The contextmenu event still fires, so Marshell's own menu works. It costs the harness its right-button reports, which none of the three documents using.

## Findings

### Which layer pastes

- **xterm.js (source, master, fetched 2026-12-07; Marshell has `@xterm/xterm ^6.0.0`, `package.json`).**
  - `src/browser/CoreBrowserTerminal.ts` ~lines 382-394: on `contextmenu` (Firefox: `mousedown` button 2) it calls `rightClickHandler`, which moves the hidden textarea under the cursor and, if `rightClickSelectsWord` is set, selects a word, so the browser's own menu can Copy/Paste. It does not call `preventDefault` and does not paste. Source: https://github.com/xtermjs/xterm.js/blob/master/src/browser/CoreBrowserTerminal.ts and `Clipboard.ts` (`rightClickHandler`).
  - `src/browser/services/MouseService.ts` (`_handleMouseDown`, ~lines 226-235): `mousedown` is bound on the terminal element. If mouse events are active and selection is not forced (Shift, or Alt on mac with the option), it sends the event to the program; `button < 3` maps to left, middle and right, so the right button is reported. Mouseup and drag listeners go on the `document` only after a reported mousedown.
  - So with a harness that turns mouse reporting on (Claude Code fullscreen, Codex and Antigravity alt-screen), xterm.js hands the right press to the harness and the harness decides.
- **Marshell, this checkout (`origin/main` 60682b34):** `grep` for `contextmenu`, `mouseup`, `button === 2`, `rightClick` under `src/` finds only the sidebar's row menu (`src/features/sidebar/rowMenu.test.ts`). `src/features/terminal/TerminalView.tsx` handles `paste` (capture phase, image-only paste, line 373-385) and filters mouse reports from typing (line 46), nothing for the right button. So the terminal's own right-click menu named in the issue is not in this checkout; the conflict is with a menu that is planned or lives elsewhere. Whatever it is, a `contextmenu` listener would fire next to the harness's paste.
- **Claude Code (documented, changelog https://raw.githubusercontent.com/anthropics/claude-code/main/CHANGELOG.md, read 2026-12-07):**
  - 2.1.287: "Changed right-click paste on Windows and Linux, and middle-click paste on Linux, to happen when the button is released; moving the pointer away before releasing cancels it."
  - 2.1.157: "Fixed right-click paste duplicating the clipboard in the VS Code, Cursor, and Windsurf integrated terminals" (VS Code's terminal is xterm.js, so Claude Code detects such hosts and handles the double paste).
  - 2.1.143: "Fixed right-click paste in `claude agents` on Windows Terminal and WSL." 2.1.147: GNOME Terminal right and middle-click paste.
  - A host terminal that pastes on its own (Windows Terminal) would not need these fixes, which is why I read it as Claude Code's own handling. **Caveat:** Claude Code is closed source and I did not run a session (barred), so this is an inference from the changelog, not an observed event.
  - Fullscreen docs (https://code.claude.com/docs/en/fullscreen, "Keep native text selection"): "Right-click and middle-click paste continue to work on terminals that support them", with `CLAUDE_CODE_DISABLE_MOUSE_CLICKS=1`. This sentence blames the terminal, which fits the case where Claude Code does not capture the mouse.

### Claude Code's switch

- Documented: `CLAUDE_CODE_DISABLE_MOUSE=1` (env var, https://code.claude.com/docs/en/env-vars): "disable mouse tracking in fullscreen rendering". Effect per the fullscreen page: loses click-to-position cursor, click-to-expand, URL clicking and wheel scrolling inside Claude Code; keyboard scrolling stays. With no mouse tracking xterm.js stops reporting, and right-click goes to xterm.js's textarea route (the browser menu, no paste).
- `CLAUDE_CODE_DISABLE_MOUSE_CLICKS=1`: wheel stays, clicks do nothing, but the docs say right-click paste still works.
- Settings keys found in https://code.claude.com/docs/en/settings-reference that touch the mouse: `copyOnSelect` (in `~/.claude.json`, not `settings.json`, default `true`), `wheelScrollAccelerationEnabled` (v2.1.174+), `tui`. None is about right-click paste.
- **This PC:** `claude --version` printed `2.1.337 (Claude Code)`. `grep -a` of the binary for `CLAUDE_CODE_[A-Z_]*(PASTE|MOUSE|CLICK)` finds only `CLAUDE_CODE_DISABLE_MOUSE` and `CLAUDE_CODE_DISABLE_MOUSE_CLICKS`; no `rightClick`-like identifier (the code is minified, so a key with a different name could hide).
- Searched and not found: "right-click" / "middle-click" / "context menu" in the full docs text (`llms-full.txt`) and changelog (hits only about VS Code menus and the fixes above).
- The classic (non-fullscreen) renderer: the docs do not say whether it reports the mouse, and its right-click paste is not documented. Unknown.

### Codex CLI

- **Documented:** PR https://github.com/openai/codex/pull/48118 "Add configurable right-click paste to the fullscreen TUI": key `tui.right_click_paste`, modes `auto`, `on`, `off`; default `auto`, which "enables the fallback on Windows and Linux, including WSL when terminal detection is conclusive"; `on` also enables it on macOS; both skip SSH and recognised VS Code terminals. Pastes clipboard text "through the normal composer input path when no selection, search, or blocking view takes precedence". Merged 2026-09-25 (commit b8a1fe4). Release notes of rust-v0.158.0 (https://github.com/openai/codex/releases/tag/rust-v0.158.0): "Configure copy-on-select and right-click paste in the fullscreen TUI."
- **This PC:** `codex --version` printed `codex-cli 0.174.0`. The binary (`...\OpenAI\Codex\bin\codex.exe`) holds the strings `right_click_paste` and `right_click_paste.rs`. Config path `~/.codex/config.toml` is my reading of the key being under `[tui]`; I did not open it. The official config reference page I fetched (https://learn.chatgpt.com/docs/config-file/config-reference) did not show the key in the parts I could read (tui.alternate_screen to tui.vim_mode_default listed, no `right_click_paste`), so the docs may lag.
- To turn off: `[tui]` then `right_click_paste = "off"` (from the PR; not tried).

### Antigravity CLI (`agy`)

- Documented: the CLI changelog (https://raw.githubusercontent.com/google-antigravity/antigravity-cli/main/CHANGELOG.md) has no right-click or middle-click paste entry. It does list mouse features in the "full screen (altscreen)" mode: wheel scrolling, click cursor placement and drag selection in the prompt box, `/diff` clicks. Settings live in `~/.gemini/antigravity-cli/settings.json` (docs https://www.antigravity.google/docs/cli/settings, via a search result; I did not find a paste or mouse option there).
- Not found: any right-click paste behaviour or switch. I did not run `agy` (barred); a host-terminal-level paste or an undocumented one cannot be excluded.

### What Marshell could do

All of these leave harness config alone.

1. **Swallow the right button before xterm.js (recommended).** On the terminal's container element add `mousedown` (capture) with `if (e.button === 2) e.stopPropagation()`. xterm.js's `mousedown` listener sits on its own element (`MouseService.bindMouse`, and the selection service's at `CoreBrowserTerminal.ts` ~619), so a capture listener on an ancestor stops both. No right press is reported, so no mouseup/drag listeners are added either. The `contextmenu` event still fires, so Marshell's own menu can open from it. Breaks: any harness feature that reads the right button, e.g. a harness-drawn context menu. None of the three documents one, so this costs nothing known today. Applies equally to Claude Code, Codex and Antigravity. Not tried in a live webview.
2. **Only while the harness has mouse reporting on.** Same as 1, but check the terminal's `modes.mouseTrackingMode !== "none"` first, so plain shells keep xterm.js's native behaviour. Smaller blast radius; the right button still reaches nothing when tracking is off anyway, so the gain is only for keeping `rightClickSelectsWord` working.
3. **Turn off mouse reporting for everything** (swallow all mouse events, or hold Shift semantics): breaks the wheel scrolling, click-to-position, link clicks, `/config` clicks that the harnesses draw. Too broad.
4. **Set Claude Code's `CLAUDE_CODE_DISABLE_MOUSE=1` in the PTY's environment** (an env var Marshell sets for its own child, not a config file): turns off all Claude Code mouse features, and leaves Codex and Antigravity as they were, so it fails equal treatment. It is also an environment change for the user, so it belongs with the owner's decision on AGENTS.md's "never silently edit".
5. **Edit Codex's `tui.right_click_paste = "off"` through the config service** (preview, backup, atomic write, undo) as the issue suggests: possible for Codex only. There is no matching Claude Code key to write, so the issue's "turn that Claude Code setting off" has no target as of v2.1.337.

## Unverified

- That Claude Code, not the host terminal, pastes on a right press. The changelog implies it; I did not observe a live session or read its source. A live check would be: a throwaway Marshell build with option 1 in place, a right-click in a Claude Code tab, and see whether text still lands in the prompt.
- Whether xterm.js reports the right button inside Marshell's WebView2 (the code says yes; not run here).
- Whether Claude Code's classic renderer pastes on right-click.
- The exact `~/.codex/config.toml` section for `right_click_paste` (PR says `tui.`), and that "off" stops it on this PC's 0.174.0.
- Antigravity: absence of the feature is from docs and changelog only.

Scratch (downloads of the changelogs and xterm.js sources) was kept in `C:\Users\Home Office\AppData\Local\Temp\claude\s\946425346876\scratchpad\scout-rclick\`.
