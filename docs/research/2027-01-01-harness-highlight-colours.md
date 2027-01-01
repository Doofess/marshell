# A swapped highlight and one copy switch: what each harness and xterm.js allow

- **Date:** 2027-01-01. Feeds a piece after spec #791; nothing is built from it.
- **Question:** the owner wants a mouse highlight to swap text and background in every harness (as Codex CLI draws it), and one StackADE switch to set each harness's own copy-on-select setting. StackADE steps in only where a harness cannot.
- **Added the same day (question 6):** with StackADE's switch off, what closes a session, and can Ctrl+C be kept from doing it?
- **How:** docs, source and shipped bundles. No harness session was started, no config or credential file was opened, nothing was written outside this note. **Nothing here was tried.**
- **Reads:** *documented* (vendor docs), *source* (public source at a tag), *bundle* (strings or minified code in the shipped program), *inferred*.

## Answer first

The swapped look everywhere is **not reachable by settings**. Codex, Kimi (fullscreen) and opencode V1 already swap. Claude Code, Copilot, Amp and opencode V2 draw a colour of their own and none of them has a "swap" choice. StackADE's own highlight cannot swap per cell with one colour pair either. The copy switch reaches everyone with a setting except Amp's typing box; opencode V1 takes it only at launch, by environment variable.

**Ctrl+C closing a session** (section 6): only opencode (documented) and, probably, Amp can take the exit off Ctrl+C. Codex is the hard case: at an idle, empty box it quits on the first press, with no warning.

| Harness (version read) | Highlight today | Can it be made to swap? | Copy setting, default on Windows |
| :- | :- | :- | :- |
| Codex CLI 0.180.0 | swaps per cell | already | `tui.copy_on_select`, `auto` |
| Claude Code 2.1.358 | `selectionBg`, text keeps its colour | **no** | `copyOnSelect`, `true` |
| Kimi Code 2.12.0, fullscreen | swaps per cell | already | `copy_on_select`, `true` |
| opencode V1 1.19.6 | swaps per cell | already | environment variable only, off |
| opencode V2 2.7.0 | themed background and text | **no** (a fixed pair only) | `terminal.copy`, `manual` |
| Copilot CLI 1.0.129 | themed background, text mostly kept | **no** | `copyOnSelect`, `false` |
| Amp 0.0.1798819236-ga1af33 | grey background, text kept | **no** | `amp.terminal.copyOnSelect`, `true` |
| Antigravity CLI 1.6.7 | not found | not found | `copyOnSelect`, on |

## 1. Claude Code

- **No key for the highlighted text's colour.** The token reference lists `selectionBg` ("Background of text selected with the mouse", fullscreen only) and no selection foreground (documented, https://code.claude.com/docs/en/terminal-config#create-a-custom-theme). The 2.1.358 binary has `selectionBg`, `setSelectionBgColor`, `withSelectionBg` and no `selectionFg` or `selectionForeground` (bundle; its code is not readable). `inverseText` is for text on badges.
- **The text keeps its own colour:** inferred from the missing key and from the pixels in `2027-01-01-harness-own-highlight.md` (plain text only).
- So a light `selectionBg` under light text is unreadable: `selectionBg` = the text colour would hide plain text completely. A swap is not possible.
- **A way to inverse:** the binary also has `withInverse`. Whether a theme can leave `selectionBg` unset to reach it: not found. Invalid values are ignored, so the preset's colour stays (documented).
- **File and keys** (documented): `~/.claude/themes/<slug>.json` with `name`, `base` and `overrides`. Colours are `#rrggbb`, `#rgb`, `rgb()`, `ansi256(n)` or `ansi:<name>`. Chosen by `"theme": "custom:<slug>"`, a key allowed in any settings file (https://code.claude.com/docs/en/settings-reference#theme). So `--settings` could set it for one launch (inferred).
- **Running session:** the themes folder is watched and edits apply without a restart; a first theme file may need one restart (documented). A change of the `theme` key: settings files are reloaded, and `theme` is not among the keys listed as read only at start (inferred from https://code.claude.com/docs/en/settings#when-edits-take-effect).
- **What a custom theme loses:** `base` is one of `dark`, `light`, `dark-daltonized`, `light-daltonized`, `dark-ansi`, `light-ansi`. **Not `auto`** (documented). A person on `auto` would stop following light and dark; any other preset can be the base.

## 2. Kimi Code, Copilot CLI, Amp, opencode

| | Kimi | Copilot | Amp | opencode V1 | opencode V2 |
| :- | :- | :- | :- | :- | :- |
| File | `~/.kimi-code/tui.toml` | `~/.copilot/settings.json` (JSONC) | `%USERPROFILE%\.config\amp\settings.json(c)` | none | `~/.config/opencode/cli.json` |
| Key, values | `copy_on_select`, boolean | `copyOnSelect`, boolean | `amp.terminal.copyOnSelect`, boolean | `OPENCODE_EXPERIMENTAL_DISABLE_COPY_ON_SELECT` (unset means disabled on Windows) | `terminal.copy`: `manual`, `select`, `primary`, `both` |
| Ctrl+C on a highlight, setting off | copies, clears | copies | transcript: copies, clears | copies, clears | copies, **highlight stays** |
| Ctrl+C, no highlight | turn running: clears typed text, else stops the turn. Idle: clears text, twice exits | cancel or clear, twice exits | `Ctrl+C Ctrl+C` quits | typed text: clears it. Empty: **exits** | same as V1 |
| Running session sees a file change | no: next start or `/reload-tui` | unknown | yes, inferred | not applicable | yes |
| Rewrites the file itself | yes | yes | yes, inferred | not applicable | yes |

- **Kimi** (source, tag `@moonshot-ai/kimi-code@2.12.0`; setting documented): `editor-keyboard.ts` for Ctrl+C. On a change it re-reads the file, then **writes the whole file again from the keys it knows**, so comments and unknown keys are lost; an outside edit of `copy_on_select` survives. Highlight: reverse video (`tui-dom-screen`, `CellAttr.Inverse`; `tui-alt-screen.ts`, `ESC[7m`). It sets the attribute, so a cell already reversed shows no highlight. No selection colour in its theme colours. In `regular` mode the terminal's own highlight applies.
- **Copilot** (default: documented, https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference; the rest bundle, `cli-main.js` of the v1.0.129 release): `applySelectionHighlight` sets the theme's `selectionBackground` (`github` theme: `#264F78` dark, `#ADD6FF` light; other themes use ANSI colours), keeps the text colour unless a test judges it against that background (then the default colour), and uses inverse only when no selection colour is set. Themes are the five presets; no selection key, no custom theme found. The changelog says `NO_COLOR` keeps selections visible without colour, which would drop every colour. The file is also written by `/settings` and `copilot config`. Live pickup: searched the docs page, the changelog and the bundle, nothing.
- **Amp** (bundle, `amp.exe`; key, path and exit chord documented, https://ampcode.com/docs/cli/settings and /docs/cli/keybindings): transcript highlight is ANSI 256 colour 239 (dark) or 252 (light), or the colour scheme's `selection`, with the text colour kept; no swap setting and no custom theme file found.
  - **The typing box copies on release whatever the setting says:** its text field is built with `copyOnSelectionEnabled:!0`. Only the transcript reads `terminal.copyOnSelect`. Ctrl+C on a highlight inside the box: not found.
  - Live pickup: the config is subscribed to and a file watch helper exists; that the helper watches this file was not shown.
- **opencode** (source, tags `v1.19.6` and `v2.7.0`):
  - V1: no `selectionBg` in the TUI, so OpenTUI 0.4.5 swaps each cell (`zig/buffer.zig`; where a cell has no background the text is black). No colour setting. Ctrl+C with the variable unset on Windows: `util/selection.ts`.
  - V2: `renderer.setSelectionColors(background.selection, text.selection)` (`context/theme.tsx`). By default the focused primary action colours. A custom theme in `~/.config/opencode/themes/` can set `background.selection` and `text.selection` (documented, https://opencode.ai/v2/docs/cli/theme/; a new file needs a restart). That is one fixed pair, and replaces the person's theme.
  - V2 file: watched (`tui/src/config/index.tsx`), written through a lock, a temporary file and a rename, keeping comments (`cli/src/config/config.ts`). `OPENCODE_CLI_CONFIG_CONTENT` is merged over the file, **a per-launch route**.
  - Interrupting a turn is Escape, not Ctrl+C, in both.

## 3. Antigravity CLI

- **How it draws a mouse highlight: not found.** Searched `antigravity.google/docs/themes.md`, the changelog (highlight, selection colour, reverse, inverse), and the 1.6.7 binary for selection style names.
- **Colour setting:** custom schemes in `~/.gemini/antigravity-cli/themes/` (1.6.1+), chosen by `colorScheme`; 23 colour roles, **none for selection** (documented, https://antigravity.google/docs/themes.md). `accent` is described as "Highlights, active selections, prompt chevron, active tabs, and cursor fallback"; whether that includes a mouse highlight is unclear.
- Inline rendering leaves the mouse to the terminal (earlier note), so there StackADE's highlight applies.

## 4. StackADE's own highlight (xterm.js 6.0.0, WebGL addon 0.19.0, read in the main checkout's `node_modules`)

**Where StackADE sets it:** only `selectionBackground`, at `src/features/terminal/palettes.ts:17` (`#3a3a3a`) and `:43` (`#d6d3d1`), and `terminalTheme.ts:50` for imported schemes. The High contrast palettes inherit the first two. `selectionForeground` and `selectionInactiveBackground` are not set; the inactive one then equals the active one.

**WebGL renderer** (`CellColorResolver.ts`, `ThemeService.ts`):

- A cell with the default background takes `selectionBackground` exactly.
- A cell with its own background, or reversed, takes a **50% mix** of its background and `selectionBackground`.
- `selectionForeground`, if set, replaces every highlighted text colour.

**DOM renderer** (the fallback): every highlighted cell takes `selectionBackground` flat, with `selectionForeground` if set.

**So one pair does not give the swapped look.** With `selectionBackground` = the terminal's foreground and `selectionForeground` = its background:

| Cell (WebGL) | Result | Codex's reverse video gives |
| :- | :- | :- |
| Plain text, plain background | exact swap | the same |
| Coloured text, plain background | terminal background on terminal foreground: colour lost | background-coloured text on the text's colour |
| Codex's dark box (`#3E3E3E`) | `#242424` on `#929292`, contrast about 5.0 | `#3E3E3E` on `#E5E5E5` |
| Codex's light box (`#ECEBE9`) | `#F6F5F3` on `#848280`, contrast about 3.5 (below 4.5) | `#ECEBE9` on `#1C1917` |
| A cell already reversed in default colours | computed from the code: same colours as unhighlighted text, so the highlight does not show | not checked |

The mix also explains the earlier note's `#3C3C3C` on `#3E3E3E`. `palettes.test.ts:45` would fail with a swapped pair: it asks 4.5:1 between `foreground` and `selectionBackground`.

An exact per-cell swap would have to be drawn by StackADE itself (for example decorations over the selected cells); not examined.

## 5. Qwen Code, Grok Build, Crush, Aider, Cursor CLI

No change found: Qwen Code (docs on `main`: "copied on release", only `ui.mouseTracking`), Grok Build (1.0.70, same version; nothing in its user guide), Crush (v1.2.1, `schema.json`: only `mouse`), Aider (v0.86.0; no such option). Cursor CLI: still not found; its configuration page redirects to Grok Build's docs and a search of cursor.com showed no such key.

## 6. Ctrl+C closing a session (added 2027-01-01)

**The owner's wish:** with StackADE's switch off, Ctrl+C is the copy key and shall not close a harness; its exit command does that. The harness's own setting first.

**A setting that takes the exit off Ctrl+C:** opencode (documented), and Amp (inferred: `amp.quit` set to `null`). Claude Code, Codex and Antigravity have none; for Kimi and Copilot none was found.

| Harness | Other ways out | Ctrl+C closes it when | Setting that takes exit off Ctrl+C |
| :- | :- | :- | :- |
| Claude Code | `/exit`, `/quit`; Ctrl+D twice (800 ms) on an empty box | idle: second press (the first clears typed text). Turn running: interrupts | none: reserved |
| Codex 0.180.0 | `/quit`, `/exit`; Ctrl+D once on an empty box | **first press**: empty box, no turn or review running, nothing open (or the agents overview). With typed text: the second press, no time window | none: reserved |
| Antigravity | `/exit`, `/quit`; Ctrl+D twice, empty box | idle: two presses. A turn running: the first interrupts | none: cannot be disabled |
| Kimi 2.12.0 | `/exit`, `/quit`, `/q`; Ctrl+D twice, empty box | idle: two presses within 1.5 s (the first clears typed text) | none found |
| Copilot 1.0.129 | `/exit`, `/quit`; Ctrl+D on an empty box | two presses; window not found | none found |
| Amp | `Ctrl+C Ctrl+E` (archive and quit) | `Ctrl+C Ctrl+C`; window not found | `amp.keymap` |
| opencode V1, V2 | `/exit`, `/quit`, `/q`; `<leader>q`; Ctrl+D | **first press** on an empty prompt | `app_exit` / `app.exit` |

- **Claude Code** (documented: https://code.claude.com/docs/en/interactive-mode, /keybindings, /commands). The claim still holds: Ctrl+C and Ctrl+D "are reserved and can't be rebound". With a turn running, typed text stays (earlier note). No setting found in the settings reference. The time window for the second Ctrl+C is not stated (800 ms is stated for Ctrl+D and `app:exit`). In most dialogs two presses close the dialog, and the hint after the first says whether the second closes or exits. `/exit` in an attached background session detaches.
- **Codex** (source, `rust-v0.180.0`): `DOUBLE_PRESS_QUIT_SHORTCUT_ENABLED = false`. `on_ctrl_c` in `chatwidget/interaction.rs` first lets an open popup, question, warning or history search take the key, then clears typed text; with a turn or review running it interrupts; otherwise it quits at once. With the agents overview open, a Ctrl+C nothing else takes also quits at once. `keymap.rs` reserves Ctrl+C as `fixed.interrupt_or_quit` and Ctrl+D as `fixed.quit`. `tui.keymap.chat.interrupt_turn` (default Esc) does not move it. `/quit` while a task runs asks first.
- **Antigravity** (documented: https://antigravity.google/docs/cli/reference, /docs/cli/using.md; changelog): `cli.exit` (Ctrl+D), `cli.escape` (Ctrl+C) and `cli.enter` "can't be disabled"; since 1.0.11 "the system always intercepts `ctrl+c` to interrupt active operations or exit", however `keybindings.json` maps it. Ctrl+D takes two presses too (changelog 1.0.1: "`ctrl+d` `ctrl+d`"). The global Ctrl+C and Ctrl+D work during a tool approval (1.6.6). The window, and what Ctrl+C does with typed text, are not stated.
- **Kimi** (source; `docs/en/reference/keyboard.md`): `editor.onCtrlC` is code, not a binding. While streaming or compacting, it clears typed text, else cancels; idle, the first press clears text and shows "Press Ctrl+C again to exit" for `EXIT_CONFIRM_WINDOW_MS = 1500`. Any other key disarms it. On an approval request it rejects (documented).
- **Copilot** (documented: "Cancel operation / clear input. Press twice to exit", https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-command-reference): `/exit` closes the current session and quits only when it is the last one. A highlight takes Ctrl+C first. Ctrl+D with no text exits (bundle). `sidebar.ctrlCClosesSession` (default off) adds a way to close, it does not remove one. The footer hint's wording and window: not found. A key that moves the exit: not found (searched the changelog and the config-dir reference for keybinding, keymap, rebind, shortcut; only editor key setup and a `$` shell shortcut).
- **Amp:** quit is the command `amp.quit`, default `ctrl+c ctrl+c`; `thread.archiveAndQuit` is `ctrl+c ctrl+e` (bundle). The docs say a command set to `null` in `amp.keymap` loses its default (https://ampcode.com/docs/cli/keybindings). So `"amp.keymap": {"amp.quit": null}` takes the exit off Ctrl+C (inferred: the docs do not name the command). `ctrl+c ctrl+n` and `ctrl+c ctrl+e` still start with Ctrl+C. A slash or palette name for quit: not found beyond the command "Quit".
- **opencode** (source, tags above; documented for the files): `app.exit` defaults to `ctrl+c,ctrl+d,<leader>q` and is active while the prompt is empty or not focused; `prompt.clear` (`input_clear`) is a separate binding on Ctrl+C, and interrupting is Escape. So an empty prompt exits on Ctrl+C while a turn runs too (inferred from source). V1: `"keybinds": {"app_exit": "ctrl+d,<leader>q"}` in `tui.json`. V2: `"keybinds": {"app.exit": "ctrl+d,<leader>q"}` in `cli.json`. Copying a highlight and clearing text stay.

### Where there is no setting: what StackADE could read

All inferred; none tried.

- **Two-press harnesses** show a hint after the first press, so StackADE could hold back the second while it shows. Claude Code "ctrl+c again to exit" (seen in the earlier note); Kimi "Press Ctrl+C again to exit"; Antigravity "press ... again to exit" (binary string, which key it fills in not shown); Copilot's wording not found. Claude's dialogs word it differently when the second press only closes the dialog.
- **Codex gives no warning.** The sign has to be there before the key: idle, no popup, empty box. StackADE's Codex hooks already give working (`UserPromptSubmit`) and idle (`Stop`, `Interrupt`), but no report says whether the box holds text or a popup is open; that would need the screen. Holding back every Ctrl+C while idle and without a highlight would also lose "clear the typed text" (Ctrl+U or Esc behaviour not checked).
- **Claude Code** has had an `Interrupt` hook since 2.1.335 (documented, https://code.claude.com/docs/en/hooks#interrupt). StackADE does not install it (`crates/core/src/agents/claude/hooks.rs`, `STATUS_EVENTS`).
- StackADE's own copy needs no sign: with its highlight up, it can take Ctrl+C itself and send nothing.
- **A sign that Ctrl+C will copy** (the harness's own highlight; earlier note): Claude Code's footer adds "ctrl+c to copy"; Codex's transcript footer shows "ctrl+c copy · enter copy & follow · esc clear". No such footer is recorded for a highlight in Codex's typing box.
- **A limit of reading the hint:** a fast second press or key repeat can arrive before the hint is drawn (inferred).

## Not checked

| Open point | Where to look next |
| :- | :- |
| Everything above, in a running harness | a live check |
| 1. Claude Code: that a custom theme's highlight keeps coloured text; whether `selectionBg` can be left unset to get inverse | a live check with a theme file in a test home |
| 1. Claude Code: that a change of the `theme` key, or `--settings` with `custom:<slug>`, reaches a running or new session | a live check |
| 2. Copilot: whether a running session takes up a changed `settings.json` | `runtime.node` and `cli-main.js` of the release bundle; a live check |
| 2. Amp: that the file watch helper watches the settings file; Ctrl+C on a highlight in the typing box; custom themes | `amp.exe` strings; `ampcode.com` docs; a live check |
| 3. Antigravity: how it draws a mouse highlight; whether `accent` colours it | a live check with a custom scheme |
| 4. An exact swap drawn by StackADE (decorations over selected cells) | xterm.js `registerDecoration`, `typings/xterm.d.ts` |
| 5. Cursor CLI: any copy setting | its docs could not be read; the installed program's `--help` |
| 6. Claude Code: the time window of the second Ctrl+C; the exact hint text in each state | the binary's strings; a live check |
| 6. Antigravity: the window; Ctrl+C with typed text or a menu open; the hint's full text | changelog 1.0.11 onward; `/docs/settings?tab=cli#keybindings-configuration` |
| 6. Copilot: the window, the footer hint, Ctrl+C with a dialog open; a key binding setting | `cli-main.js`; docs `/en/copilot/reference/keyboard-shortcuts` |
| 6. Amp: the chord's window; that `"amp.quit": null` works; a quit command to type | `amp config keymap`; a live check |
| 6. opencode: that removing `ctrl+c` from `app.exit` holds with a dialog open; the folder of V1's `tui.json` | `packages/tui` dialog bindings; docs `opencode.ai/docs/tui` |
| 6. Codex: what on screen shows an empty box and no popup; what else clears typed text | `tui/src/bottom_pane/chat_composer` at `rust-v0.180.0` |

## What this changes in earlier notes

- `2026-12-31-harness-copy-on-select.md` (branch `research-harness-copy-on-select`):
  - Amp's setting does not cover its typing box.
  - opencode V2 has a per-launch route, `OPENCODE_CLI_CONFIG_CONTENT`.
  - Kimi's save drops comments and unknown keys.
- `2027-01-01-harness-own-highlight.md`: it says "only Claude Code has a documented way to change one"; that way covers the background only.

## What the wish cannot reach

- **Swap:** Claude Code, Copilot, Amp, opencode V2; Antigravity unknown. StackADE's own highlight, on coloured text and filled backgrounds, unless StackADE draws it itself.
- **One copy switch:** Amp's typing box. opencode V1 only at launch. Claude Code only through `~/.claude.json`, which its sessions also rewrite (earlier note).
- **A side effect of turning copy off:** Ctrl+C then does the copying, and a second Ctrl+C can quit (opencode V1 with an empty prompt; Codex, earlier note).
