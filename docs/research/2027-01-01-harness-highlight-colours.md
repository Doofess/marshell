# A swapped highlight and one copy switch: what each harness and xterm.js allow

- **Date:** 2027-01-01. Feeds a piece after spec #791; nothing is built from it.
- **Question:** the owner wants a mouse highlight to swap text and background in every harness (as Codex CLI draws it), and one StackADE switch to set each harness's own copy-on-select setting. StackADE steps in only where a harness cannot.
- **How:** docs, source and shipped bundles. No harness session was started, no config or credential file was opened, nothing was written outside this note. **Nothing here was tried.**
- **Reads:** *documented* (vendor docs), *source* (public source at a tag), *bundle* (strings or minified code in the shipped program), *inferred*.

## Answer first

The swapped look everywhere is **not reachable by settings**. Codex, Kimi (fullscreen) and opencode V1 already swap. Claude Code, Copilot, Amp and opencode V2 draw a colour of their own and none of them has a "swap" choice. StackADE's own highlight cannot swap per cell with one colour pair either. The copy switch reaches everyone with a setting except Amp's typing box.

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

- **Kimi** (source, tag `@moonshot-ai/kimi-code@2.12.0`; setting documented): `editor-keyboard.ts` for Ctrl+C. On a change it re-reads the file, then **writes the whole file again from the keys it knows**, so comments and unknown keys are lost; an outside edit of `copy_on_select` survives. Highlight: reverse video (`tui-dom-screen`, `CellAttr.Inverse`; `tui-alt-screen.ts`, `ESC[7m`). No selection colour in its theme colours. In `regular` mode the terminal's own highlight applies.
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
| A cell already reversed in default colours | computed from the code: same colours as unhighlighted text, so the highlight does not show | swaps back |

The mix also explains the earlier note's `#3C3C3C` on `#3E3E3E`. `palettes.test.ts:45` would fail with a swapped pair: it asks 4.5:1 between `foreground` and `selectionBackground`.

An exact per-cell swap would have to be drawn by StackADE itself (for example decorations over the selected cells); not examined.

## 5. Qwen Code, Grok Build, Crush, Aider, Cursor CLI

No change found: Qwen Code (docs on `main`: "copied on release", only `ui.mouseTracking`), Grok Build (1.0.70, same version; nothing in its user guide), Crush (v1.2.1, `schema.json`: only `mouse`), Aider (v0.86.0; no such option). Cursor CLI: still not found; its configuration page redirects to Grok Build's docs and a search of cursor.com showed no such key.

## What this changes in earlier notes

- `2026-12-31-harness-copy-on-select.md` (branch `research-harness-copy-on-select`):
  - Amp's setting does not cover its typing box.
  - opencode V2 has a per-launch route, `OPENCODE_CLI_CONFIG_CONTENT`.
  - Kimi's save drops comments and unknown keys.
- `2027-01-01-harness-own-highlight.md`: Claude Code's "only way to change a colour" is the background alone.

## What the wish cannot reach

- **Swap:** Claude Code, Copilot, Amp, opencode V2; Antigravity unknown. StackADE's own highlight, on coloured text and filled backgrounds, unless StackADE draws it itself.
- **One copy switch:** Amp's typing box. opencode V1 only at launch. Claude Code only through `~/.claude.json`, which its sessions also rewrite (earlier note).
- **A side effect of turning copy off:** Ctrl+C then does the copying, and a second Ctrl+C can quit (opencode V1 with an empty prompt; Codex, earlier note).
