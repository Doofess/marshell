# UI batch live check (#312 to #317)

- Date: 2026-12-05, about 20:45 to 22:10 local time.
- Build: `fix-ui-batch` at 7ac6d60f (merged with `main` 39dd89cc), checked out as `research-ui-batch-live-check`, under `pnpm tauri dev` on Windows 11 Pro (10.0.26300). Window about 1200 x 780; viewport emulated at 1900 x 900 where a wide side pane was needed.
- Home: scratch `MARSHELL_HOME`, `CLAUDE_CONFIG_DIR`, `CODEX_HOME`, `MARSHELL_CLAUDE_SETTINGS` and `USERPROFILE`, from `live-check.ps1 start` (`MARSHELL_LIVE_CHECK=1`), CDP on port 9333. Onboarding was skipped with "Skip: use limited status" on each agent, so no hook or skill was installed.
- Scratch folders (in the session scratchpad, `~` = the profile): `lc-ui` (#312 to #315, #317), `lc-ui2` and `lc-ui3` (#316), screenshots `NN-*.png` inside them.
- Data: `lc-ui\home\Marshell\proj\sample.md` (headings 1 to 4, emphasis, bold, inline code, bullets, numbered item, blockquote, rule, link, ts fence), and a shell session in `proj` made through `sessions.create` (the launcher was driven by CDP only).
- #316 needs the app to run with `MARSHELL_DEFAULT_FOLDER` unset, which `live-check.ps1` always sets. I ran a copy of the script (scratchpad `lc-check-fakedrive.ps1`, the repo's script unchanged) that removes that variable and sets `SystemDrive` to a scratch folder (`lc-ui-drive-ok`, a folder) or to a file (`lc-ui-drive-bad`), so the real `C:\Marshell` was never made. The built path is `<SystemDrive>\` + `Marshell`.
- How it was driven: `evaluate_script` (computed styles, DOM, `document.getAnimations()`), CDP keys, CDP hover and drag, `emulate` for `forced-colors: active` and `prefers-reduced-motion: reduce` (emulated, not a real high-contrast theme), 22 screenshots. No desktop input of any kind. Palette, Settings and menus opened through CDP keys and clicks.
- Hashes: `~/.claude/settings.json` 8c25d8ee...fe9b5c and `~/.codex/config.toml` 2276b322...8a60aa are identical before and after; `~/.claude/settings.json` modified time 10:38:05 is unchanged; `~/.claude/projects` and `sessions` gained nothing (newest entries are the same two); the installed Antigravity CLI stayed at 1.5.25. `~/Marshell` has its old time (Dec 5 01:38).

## #312 Markdown in the Files pane

| Check | Result |
| --- | --- |
| Source view coloured (`#`, `*`, `**`, `_`, code, links, bullets, numbers, blockquote, rule) | Pass. Editor spans (`.cm-line`): heading text `oklch(0.74 0.12 250)` (h1), `0.75 0.13 318` (h2), `0.77 0.14 150` (h3), `0.79 0.12 68` (h4); inline code `0.77 0.14 150`; link `0.77 0.11 225`; bullets and `1.` `0.79 0.12 68`; blockquote `0.8 0.11 175`; rule `0.75 0.13 318`; fence marker and `ts` coloured. Screenshot `10-files-md-source.png`. |
| Source view styled (heading bold, `**` bold, `*`/`_` italic, markers dimmed, no layout change) | Pass. Heading and `**bold**` weight 600; `*italic*` and `_under_` `font-style: italic`; markers `*`, `_`, backtick, `#` are `oklch(0.76 0 0)` beside text `0.922` or a colour. Every `.cm-line` line-height 19.5px, no widgets. |
| Rendered view more colourful | Pass. Headings by level (h1 blue, h2 violet, h3 green, h4 orange, weight 650), bold orange, italic teal, inline code green on tinted fill, link blue underlined, blockquote teal start rule with muted text, bullets orange (`::marker`), code block on tinted fill with token colours. `09-files-md.png`. |
| Forced colors | Pass. Source: all spans `rgb(255,255,255)`, bold and italic kept (`11-fc-source.png`). Rendered: headings `CanvasText` with size 20/15/13/13px and weight 650, h2 keeps its underline rule, `strong` 650, `em` italic, link `rgb(255,255,0)` underlined, blockquote keeps its rule (`12-fc-rendered.png`). |
| Colours from tokens, contrast | Not checked in source here (computed values are all token oklch values; lightness 0.74 to 0.80 on the dark surface). Unit tests are the builder's. |

## #313 Selection bar only on the sidebar's selected terminal

| Check | Result |
| --- | --- |
| Files tab: no bar | Pass. Selected tab (`.is-selected-mark`) has no `::before`/`::after`, `border-left` 0, inset fill `oklch(0.922 0 0 / 0.07)`, text `--text-1`; width unchanged by selection (weight stays 400). |
| Settings list: no bar, fill and strong text | Pass. `Shell profiles` and the profile item: fill, `--text-1`, no pseudo-element. |
| Sidebar's selected terminal keeps bar and vendor stripe | Pass. `.session-row__bar` 3 x 16 px, `.session-row__stripe` 3 x 56 px, both present on the selected row (`13-normal-selected.png`). |
| Forced colors: Highlight outline kept | Pass. Session row, Files tab, Settings nav item and profile item: `2px solid rgb(26,235,255)` (emulated Highlight); the unselected ones `1px` CanvasText. Palette active row also `2px` Highlight. |
| Palette, normal colours | **Fail against the ruling's wording.** The palette's active row still has `border-inline-start: 3px solid var(--accent)` (`Palette.css:122-125`, `[data-active]`), a coloured bar on a selected item (`14-palette.png`, computed `oklch(0.8 0.045 75)`, 3px). The same rule appears in `Launcher.css:244` (folder list, visible in `07-folder-open.png`), `History.css:129,364`, `Onboarding.css:183` and `ReviewSheet.css`. These are not `SelectedMark`, so the ticket's tests pass, but the owner said the bar goes "everywhere except the selected terminal". |

## #314 Shell dividers do not light up

| Check | Result |
| --- | --- |
| No hover or drag colour on `.pane__divider` and `.window__side-handle` | Pass. Stylesheet scan: no `:hover` or `:active` rule on either, in or out of `forced-colors`. CDP hover: `.pane__divider` background `oklch(0.922 0 0 / 0.1)` at rest and hovered; `.window__side-handle` and its `::before` stay `rgba(0,0,0,0)`. Colour during a held mouse press could not be sampled over CDP; a CDP drag ran and `:active` was no longer set afterwards, colour unchanged. A hand drag is left to the owner. |
| Resize cursor stays | Pass. `col-resize` on both, hovered. |
| `:focus-visible` ring kept | Pass. After a key press, `.window__side-handle` and `.pane__divider` rules show `2px solid` focus outline (checked on the side-handle: `fv: true`, `2px`). |
| Forced colors: visible at rest, no change on hover | Pass. `.pane__divider` `rgb(255,255,255)` (CanvasText) at rest and hovered; the side handle was transparent at rest before the change too (diff checked), unchanged. |

## #315 Side-pane dividers do not light up

| Check | Result |
| --- | --- |
| No hover or drag colour on `.panel-stack__divider` and `.files-body__divider` | Pass. No `:hover`/`:active` rule in the loaded CSS. Hover: panel-stack `oklch(0.922 0 0 / 0.1)` both at rest and hovered; files-body the same. A CDP drag of the file-tree divider moved it (240 to 160) and left the colour unchanged. A hand drag is left to the owner. |
| Cursor and focus ring | Pass. `row-resize` and `col-resize`; both show `2px` focus outline when focused after a key press (`.files-body__divider` checked). |
| Forced colors | Pass. Both `rgb(255,255,255)` at rest and hovered. |

## #316 Default folder is C:\Marshell, asks when it can't be made

| Check | Result |
| --- | --- |
| Built-in default folder is `%SystemDrive%\Marshell`, created at start | Pass (with a fake drive, see Home). `GET /v1/default-folder`: `path` `...\lc-ui-drive-ok\Marshell`, `exists: true`, `chosen: false`, `needs_choice: false`; the folder exists on disk. A new session with no `cwd` started there. The real `C:\Marshell` was not created. |
| Settings shows the built-in | Pass. Settings, Shell profiles, "Default folder": `...\lc-ui-drive-ok\Marshell`, with "Choose folder…". |
| Failure leads to a one-time prompt, new terminals start in the home folder meanwhile | Pass. With the drive a file: `exists: false`, `needs_choice: true`; a new session's `cwd` was the home folder; after onboarding a dialog "Choose a folder for new terminals: Marshell couldn't make `...\lc-ui-drive-bad\Marshell`. New terminals start in your home folder until you choose a folder." with "Choose folder…" and "Not now" (`21-prompt.png`). |
| Prompt keyboard and forced colors | Pass. "Choose folder…" focused on open (`data-default`), Tab to "Not now", Enter answers. Forced colors: dialog `1px` CanvasText outline, focused button `2px` Highlight (`22-fc-prompt.png`). `aria-modal` true, labelled and described. |
| Asked once | Pass. After "Not now": `default_folder_asked: true`, `needs_choice: false`, `default_folder` null; no dialog after a reload. |
| "Choose folder…" saves the choice | Left to the owner (opens the native folder picker, which CDP can't reach). |
| `MARSHELL_DEFAULT_FOLDER` and a chosen folder win; `~/Marshell` untouched | Override: pass in the first run (`lc-ui`, Settings showed the override path). Chosen folder winning is covered by the builder's test only. `~/Marshell` modified time unchanged (Dec 5 01:38); the build never touches it. |

## #317 Launcher choice chips open dropdowns

| Check | Result |
| --- | --- |
| Shell, agent, folder, mode open dropdowns; Administrator is still a toggle | Pass. Shell `combobox` + `listbox "Shells"`, agent `listbox "Agents in <shell>"`, mode `listbox "Modes"` (Manual, Plan, Auto-edit, Full auto, Bypass), folder chip becomes a filter input with `listbox "Folders"`. Administrator: `role=checkbox`, no `aria-haspopup`, toggled false/true/false, no menu. |
| Motion: grows from the chip upward, 150 to 200 ms ease-out; items fade; closing shrinks back | Pass. Opening: `launcher-drop-open` 180 ms (clip-path from the chip's height) on `.launcher__menu` and `launcher-drop-items` 180 ms on each row; the menu sits above the chip (`04-shell-open.png`). Closing: `launcher-drop-open 0.14s cubic-bezier(0.2,0.8,0.2,1) reverse forwards`, menu removed after about 140 ms, `aria-expanded` false. |
| Keyboard: Enter, Space, Alt+Down open; arrows move; Enter picks; Esc closes and returns focus to the chip | Pass. Alt+Down opened the shell menu; ArrowDown moved `aria-activedescendant` to row 1; Enter picked "Windows PowerShell"; Space and Enter opened the mode menu; Esc closed the menu only (dialog stays) and focus stayed on the chip (`Shell: PowerShell 7`). |
| Semantics | Pass. Chip: `aria-expanded`, `aria-controls` (menu id), `aria-haspopup=listbox`; menu `role=listbox`; rows `role=option` with `aria-selected` on the current one. |
| Letter picks | Partial. Pressing `p` on the open mode menu changed the mode to Plan (`Mode: Plan`, `aria-selected` on Plan) but left the menu open with the active marker still on "Manual" (`06-mode-after-letter.png`). The menu and the choice disagree until Esc. |
| After a pick, focus | Observed. A pick by Enter or by click closes the menu and moves focus to the first-prompt box, not to the chip. The ticket asks for focus on the chip only for Esc. |
| Click outside closes without picking | Pass. A CDP click on the "running" text closed the agent menu; the chip still read `Agent: Claude`. |
| Forced colors | Pass. Menu `1px` CanvasText outline, rows `1px` outline, active row `2px solid` Highlight, selected row Highlight, all content visible (`08-fc-agent-menu.png`). |
| Reduced motion | Pass. With `prefers-reduced-motion: reduce`: open leaves no animation (`animation-name: none`, rows opacity 1), close removes the menu in the next frame. |
| Menu over the side pane calls `useCoverPage` | Not checked (no browser page was open). |
| Mouse pick | Pass with a synthetic `click` on the option (the CDP snapshot gives the rows no uid): picked Codex, menu closed. |

## Console

Pass. `list_console_messages` (error and warn) on `lc-ui` shows one 422, caused by my own malformed `sessions.create` call (no `cols`); the later runs show none. No CSP violation, no uncaught error. A Chromium issue "A form field element should have an id or name attribute" (count 3) appeared once.

## Findings

1. **The accent start bar remains on the palette's active row and on four other lists.** `Palette.css:122-125`, `Launcher.css:244`, `History.css:129,364`, `Onboarding.css:183`, `ReviewSheet.css` draw `border-inline-start: 3px solid var(--accent)` on an active or selected row. #313 says the bar goes everywhere but the sidebar's selected terminal and lists the palette in its live check. Not fixed; a follow-up ticket (or a ruling that "active row" differs from "selected item") is needed.
2. **Launcher: a letter typed on an open dropdown changes the choice but not the active row.** Menu stays open, `aria-activedescendant` points at the old row. Not fixed.
3. **Launcher: focus after a pick goes to the prompt, not the chip.** Probably intended (Tab moves on); ticket is silent. Not fixed.
4. **The agents dropdown is clipped at the top** at this window height (6 of 8 rows visible in `08-fc-agent-menu.png`); it scrolls inside, so nothing is lost. Not fixed.
