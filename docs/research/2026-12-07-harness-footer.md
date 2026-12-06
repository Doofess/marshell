# Hiding the area under a harness's prompt input (2026-12-07)

Question (the owner): in a Claude Code terminal inside Marshell, can Marshell hide everything under the prompt line (the user's status line, the permission-mode line, the background-agents list) and push the prompt input to the very bottom? Same question for Codex and Antigravity, and whether a terminal host can safely clip rows.

Versions read on this PC: Claude Code 2.1.337 (`claude --version`), Codex CLI 0.174.0 (`codex --version`), agy 1.5.25 (`agy --version`). Each finding is marked **this PC** or **documented** (URL).

## Answer

1. **No single switch does all of it, in any of the three harnesses.** What each can hide:

   | Row | Claude Code 2.1.337 | Codex 0.174.0 | Antigravity (agy) 1.5.25 |
   |---|---|---|---|
   | Status line | Yes: remove `statusLine`, or a mod's `StatusLine` hook answers an empty Box | Yes: `tui.status_line` (documented as `null`; TOML has no null, so the writable form is unprobed), or `/statusline --clear` for one session | Yes: `statusLine.enabled = false` (the built-in line then shows) |
   | Mode / permission hint | **No setting, no mod surface found.** A mod can rewrite only the hint after the label | No approval or permission label in the footer source; only a "Plan mode" label | Not found in the docs |
   | Agents / background list | Subagent rows: a mod's `AgentRow` can hide each (`isHidden`). The `main` row: no | No such list found (an active-agent label only) | Yes: `hideActiveItems = true` |
   | Prompt at the very bottom | **Not even in fullscreen.** The footer stays under the input | Alt screen is a setting; footer not shown to be removable | `altScreenMode`; footer stays |

2. **A terminal host cannot hide rows of a TUI safely: no.** Clipping rows in xterm.js hides what the TUI draws there (the footer is not fixed in height, and permission dialogs and pickers draw at the bottom). Details in section 3.

3. **Marshell's own prompt line is not a stand-in today.** It is a designed component that the live app switches off (`composer={false}`, `statusBar={false}`).

4. **Owner's PC already runs fullscreen.** `~/.claude/settings.json` holds `"tui": "fullscreen"` (this PC, 2026-12-07; only that key read). So the layout the owner sees (input fixed at the bottom with the footer below it) is Claude Code's fullscreen layout. Marshell sets no renderer variable at launch (grep of `crates/` and `src/` for `NO_FLICKER`, `DISABLE_ALTERNATE_SCREEN`, `ALT_SCREEN_FULL_REPAINT`, `DISABLE_MOUSE`: no match, 2026-12-07), so inside Marshell the setting rules. Switching renderer will not remove the footer. Marshell's xterm.js already handles an alternate-screen program losing rows (`2026-11-09-resize-fixes-live-check.md` item 4: Codex on the alt screen, cursor parked on the last row).

## 1. Claude Code

### 1a. Status line

- **documented** (https://code.claude.com/docs/en/statusline, fetched 2026-12-07): the status line "renders in its own row above the built-in footer badges and doesn't replace them". Settings object `statusLine`: `type`, `command`, optional `padding` (default 0), `refreshInterval` (min 1), `hideVimModeIndicator` (hides the `-- INSERT --` text below the prompt).
- **Disable:** `/statusline delete|clear|remove it`, or delete the `statusLine` field in settings.json (same page). With `disableAllHooks: true` outside managed settings, only a managed `statusLine` runs.
- **Moving it:** no option moves it. It is always under the prompt, above the hint row.
- **Arrivals** (CHANGELOG.md on github.com/anthropics/claude-code, read 2026-12-07): `refreshInterval` in 2.1.97; `tui` setting and `/tui` in 2.1.110; `CLAUDE_CODE_NO_FLICKER` in 2.1.89. `hideVimModeIndicator` is in the docs and in the binary's schema (**this PC**, 2.1.337 strings: "Hide the built-in `-- INSERT --` / `-- VISUAL --` indicator below the prompt"); the changelog has no line for it, so its arrival version is not found.
- **Marshell consequence:** Marshell's install chain (PLAN.md "Status line chaining", line 618) replaces `statusLine.command` with its own bridge (`marshell-hook statusline --agent claude`), which runs the user's saved command and prints its stdout unchanged. Deleting `statusLine` would cut Marshell's own feed of context, usage and cost. The bridge is the one place that already sits between the command and the screen, so it could print nothing and still feed the core. That is a code change, not found as a feature today.
- **Fullscreen caveat** (the d.ts for the mod `StatusLine` surface, 2.1.337): "In fullscreen a command keeps one row, blank where nothing is drawn." So with a command configured, one blank row can remain in fullscreen even when it prints nothing. Not probed live (no session started).

### 1b. Permission-mode line ("bypass permissions on · shift+tab to cycle")

- **documented:** no key found. Settings reference and interactive-mode pages list `permissions.defaultMode` (which mode the footer shows at start) and no key that hides the indicator. Searched: https://code.claude.com/docs/en/settings-reference (first 100,000 characters of 474,681; the rest not read), /settings, /interactive-mode, /env-vars (first 100,000 of 194,808).
- **this PC** (binary strings, 2.1.337): the footer component takes props `suppressHint` and `suppressHintExceptStatusline`, `hideVimModeIndicator`, `mode`. I could not trace where `suppressHint` is set (minified); it is internal, not a setting. Labels `accept edits on`, `plan mode on`, `auto mode on` sit in a table in the binary. The full "bypass permissions on" string was not found as one literal (it is built from parts).
- **Mods** (see section 5): `PromptHint` rewrites the hint only, not the mode label. `SessionMode` is the dim labels at the footer's right (`focus`, `memory paused`), not the permission mode.
- The mode can be changed from the `--permission-mode` flag, but that picks the mode, not its display.

### 1c. Background-agents list

- **documented:** `disableAgentView` (setting) and `CLAUDE_CODE_DISABLE_AGENT_VIEW=1` turn off agent view, `claude agents`, `--bg`, `/background` and the supervisor. That is a different feature from the rows under the prompt; I found no evidence it removes them. `CLAUDE_CODE_DISABLE_BACKGROUND_TASKS=1` removes `run_in_background`, Ctrl+B and automatic backgrounding, so fewer rows would appear, but the `main` row's list is not documented as hidden by it. Not probed.
- **The old per-row setting is gone:** `subagentStatusLine` was "Removed" in 2.1.323 (CHANGELOG), yet the 2.1.337 binary still holds the string "subagentStatusLine is deprecated in favor of mods and will stop working in a future release" (**this PC**). The two disagree; the mod `AgentRow` surface is the replacement either way. Open lead: the d.ts says `isHidden: false` can "show a row that arrives hidden by the person's settings", which implies some settings path that hides subagent rows in 2.1.337 (possibly the leftover `subagentStatusLine` code). Not traced; not found in the docs pages searched.
- `Ctrl+T` toggles the to-do checklist in the status area; it is not the agent list (interactive-mode page).

### 1d. Full-screen renderer (flicker-free, alternate screen)

- **documented** (https://code.claude.com/docs/en/fullscreen): `/tui fullscreen` saves the `tui` setting and relaunches; `/tui default` (2.1.327 added the name `/tui classic`) goes back. `CLAUDE_CODE_NO_FLICKER=1` forces it for one launch; `CLAUDE_CODE_DISABLE_ALTERNATE_SCREEN=1` forces classic and wins over the setting. "The input box stays fixed at the bottom of the screen instead of moving as output streams in."
- **It does not remove the footer.** The same page and the mod d.ts describe the footer, the status line and the hint row as still drawn in fullscreen ("the fullscreen footer has a label on its right", CHANGELOG 2.1.332; status line "keeps one row" above). So "input at the very bottom" is not offered: the input is fixed *above* the footer.
- Windows notes: mouse capture on by default (`CLAUDE_CODE_DISABLE_MOUSE=1` turns it off, keeps the renderer); on Windows ConPTY hosts, stale cells can remain, and `CLAUDE_CODE_ALT_SCREEN_FULL_REPAINT=1` repaints every cell each frame. Claude Code turns that on itself for background sessions and agent view on Windows. Over SSH from Windows it starts classic.
- Default: fullscreen for a first use on or after May 6, 2026 where feature flags are fetched (fullscreen page table).

## 2. Codex and Antigravity

### Codex CLI 0.174.0

- **documented** (https://learn.chatgpt.com/docs/config-file/config-reference, second half of the page, fetched 2026-12-07): `tui.status_line` (`array<string> | null`, ordered footer item ids; `null` disables), `tui.alternate_screen` (`auto | always | never`, default `auto`; `auto` skips the alternate screen in Zellij), `tui.terminal_title`, `tui.show_tooltips`, `tui.animations`, `tui.collapse_turn_details`, `tui.vim_mode_default`. The valid item ids and the default of `tui.status_line` are not on that page.
- **documented** (https://learn.chatgpt.com/docs/cli/slash-commands): `/statusline` configures the footer fields and persists to `tui.status_line`; items include model, model+reasoning, context stats, rate limits, git branch, token counters, session id, directory, version. `/statusline --clear` "hides all items for the session".
- **this PC** (`codex --help`, 0.174.0): `-c, --config <key=value>` overrides a config value for the run without writing `~/.codex/config.toml`, so a launch with `-c tui.status_line=[...]` changes nothing on disk (value form not probed, no session started). `--no-alt-screen`: "Disable alternate screen mode". `codex features list` shows `tui_extensions_statusline` (experimental, off), `tui_workspace` (stable, on).
- **What Codex draws under the composer** (**documented**, source: `codex-rs/tui/src/bottom_pane/footer.rs` on github.com/openai/codex main, fetched 2026-12-07; main may be ahead of 0.174.0): one footer row whose mode (`FooterMode`) is `ComposerEmpty` (shortcuts hint "for shortcuts"/"for agents", mode label, status line), `ComposerHasDraft` (no shortcuts hint; "to queue message" while a task runs), `HistorySearch`, `QuitShortcutReminder`, `EscHint` or `ShortcutOverlay`. On the right: "N% context left" (`context_window_line`), the plan-mode label ("Plan mode", with "(shift+tab to cycle)"), a goal-status label and "IDE context". The file draws **no approval or permission-mode label**. So Codex's equivalent of the owner's three rows is one row, and the status line is the only part with a documented off switch (`status_line_enabled` from `tui.status_line`); the hints and the context figure have no setting in that file (the caller decides). Not read: the caller (`ChatComposer`).
- **Not found:** an agents list under the Codex composer (the footer shows an "active agent label" only), and a setting for the context-left text. Searched the config reference, CLI reference, slash-commands page and `footer.rs`. Existing notes (`codex-cli.md`, `2026-10-24-codex-*.md`) say nothing on the footer.
- **TOML has no `null`:** the docs say `null` disables `tui.status_line`, but `config.toml` and `-c` cannot spell it; the writable form (probably an empty array) is not documented and not probed.

### Antigravity (agy) 1.5.25

- **documented** (https://www.antigravity.google/docs/cli/statusline): `statusLine` in `~/.gemini/antigravity-cli/settings.json`: `type`, `command`, `padding` (blank lines above, default 0), `stack_with_default` (default false), `enabled`. The built-in status line sits "at the bottom of the TUI prompt panel"; a custom script replaces it "below the prompt box". Disable: `enabled: false` (the built-in line returns) or `/statusline delete`. After 30 consecutive failures the CLI stops running it ("Statusline disabled after 30 consecutive failures"); `/statusline enable` retries.
- **documented** (vendor schema https://antigravity.google/schemas/v1/settings.json, fetched 2026-12-07): `hideActiveItems` (default `false`: "Hides the list of active subagents and background tasks below the prompt"), `altScreenMode` (`"default" | "always" | "never"`), `showTips` (default true), `showFeedbackSurvey` (default true), `agentMode` (start mode), `title`. No `footer`, `fullscreen` or mode-label property.
- **this PC** (`agy --help`, 1.5.25): `--settings` "Settings for this session only, never saved: a JSON object of settings.json keys, inline or as a file path". So Marshell can launch with `--settings '{"hideActiveItems":true}'` and edit no file. Not checked against the binary's strings (the guard allows only `--version`, `--help`, `models` from the shell), and not run.
- The earlier note `antigravity-notes/05-ui-design-and-brand.md` says agy has no running status line; `antigravity-notes/README.md` already records that this is contradicted (agy has `statusLine`). This note agrees with the README.

## 3. Can a terminal host hide rows of a TUI safely? No.

Reasons, from how Marshell's terminal works and from the xterm.js API:

1. **The harness draws to the size the host tells it.** `TerminalView.tsx` (`FitAddon` at line 226, `socket.resize` at lines 143 and 333) fits xterm.js to its element (`FitAddon`) and sends `cols, rows` to the PTY (`socket.resize`). The TUI then places the footer inside those rows. If the host reports fewer rows to "cut off" the footer, the TUI draws a new footer at the bottom of the smaller grid; nothing disappears.
2. **Clipping only the display (CSS or a smaller viewport over the same grid)** hides the bottom N rows. A full-screen TUI addresses rows by cursor position (CUP, scroll regions) and xterm.js keeps the whole grid (`Terminal.rows` is the PTY size; the cursor ranges over `0..rows-1`, xterm.js typings). The footer's height is not fixed: the status line may take up to five rows (`maxRows` in the mod d.ts), the agents list grows with subagents, and a task list, survey or notice takes rows too. A fixed clip would either cut the prompt or leave the footer.
3. **The bottom is where dialogs draw.** Permission prompts, `/model` pickers and the `/` menu draw there; Claude Code's changelog has repeated fixes for panels "cut off" in short windows. Clipping them would hide an approval the person must answer (Marshell blocks its own prompt line while a session waits, PLAN.md:142, precisely so a request is answered knowingly).
4. **The cursor sits in the prompt**; with rows clipped below, hit-testing, selection and the IME position still use full-grid coordinates.
5. **The only safe levers are the harness's own**, which change what is drawn instead of hiding it.

Not probed with a running session (none was started, per the brief); the reasoning is from the API and from Marshell's code.

## 4. Marshell's own prompt line

- **Definition** (GLOSSARY.md:174): "The input docked under an agent CLI's terminal." Avoid "composer".
- **Where it lives:** `src/features/composer/Composer.tsx` (130 lines), mounted in `src/features/window/MainWindow.tsx:650-653` in a fixed-height slot (`COMPOSER.full`, 66 px per PLAN.md:142). `hasPromptLine` (`src/features/sidebar/promptLine.ts`) is false for plain shells and tools.
- **What it does today:** a designed bar with a textarea, Send/Queue, tool chips (`/`, `@`, attach) and a notice row. It computes a state (empty, typing, working, waiting, ended) and blocks input while a session waits on the user or has ended. The textarea has no submit handler: `<form>` with a `defaultValue` field and no `onSubmit`/bytes to the PTY in this file.
- **Not live:** `LiveApp.tsx:2894-2895` passes `composer={false}` and `statusBar={false}`. `docs/superpowers/plans/2026-10-17-phase-2.5b-pdf-regions.md:10` says the live app runs with `composer={false}` until phase 3. The row-fill features (`marshell send`, `--prompt`, region to prompt) work by bracketed paste into the harness's own input, with no Enter (PLAN.md:878, 1154).
- **Can it stand in for the harness's input?** Not as built:
  - it would have to send typed text as PTY bytes (and Enter) and handle the harness's own input features: `/` and `@` menus, history, multi-line, image paste, vim mode, queued messages while working, and permission/question prompts that read the keyboard. PLAN.md:142 says "The terminal itself stays typeable", so the harness's own input stays on screen anyway.
  - the harness would still draw its own input box, status line and hint inside the terminal. Marshell's bar would not remove them; it would duplicate the input.
- **Overlap with the harness's status line:** Marshell's status bar (`StatusBar.tsx` + `StatusStrip.tsx` + `stripItems.ts`, PLAN.md:143) is designed to carry the same facts as the user's `statusline.py`: model and effort, context % with a bar, 5-hour and 7-day limits with reset time, cost, session time, uncommitted changes, MCP health, version, skills, venv, ports (`ItemId` in `stripItems.ts`). Items for an unknown value are left out. It also starts with the terminal's name. The live app does not show it yet. Marshell's per-CLI data is in `docs/research/2026-10-10-cli-data-sources.md` (only project, branch, elapsed time, ports, venv and version are universal), so for Codex and agy the strip would hold less than a Claude status line.
- **The permission mode:** the prompt line's tool row shows `row.mode` (`Composer.tsx:105`) with a caution tone, so the mode is already Marshell's data (from the launch mode and hooks).

## 5. Claude Code mods (added after the coordinator's second question)

Read from the installed build: `C:\Users\Home Office\AppData\Local\Temp\claude\bundled-skills\2.1.337\<hash>\plugin-authoring\types\claude-code.d.ts` (31,969 lines; the two 2.1.337 copies are identical, md5 `46fe150564c4db444485031e2354af97`). Claude Code 2.1.337. Nothing was loaded or installed. The 2.1.332 mod API facts in `C:\dev\agent-wiki\shared\claude-code-engine-facts.md` hold for 2.1.337 as follows.

**(a) Can each surface return nothing (hide the row), or only restyle it?**

| Surface | Hide? | Source (d.ts 2.1.337) |
|---|---|---|
| `StatusLine` | **Yes.** "A hook rewrites `text` alone, answers an empty Box to hide it, or draws its own Box, Text and Link". Raised on the terminal surface only. It is asked "whether or not the person's settings name a `statusLine` command". Caveats: "In fullscreen a command keeps one row, blank where nothing is drawn"; where managed settings name the command (`isManaged`), the engine draws that output above this site and a hook adds rows under it only. | the `StatusLine` entry (about line 15640-15690) |
| `AgentRow` | **Yes, per subagent or teammate row:** `isHidden: true`, or `body: ""` "hides the row as `isHidden` does". "Whether the row is left out of the list: of its drawing, its count and its keys." Hiding never removes the agent from the full list. **Not raised** "for the `main` row, a workflow's or the folded idle summary". So the `main` row and the idle summary cannot be hidden by a mod. | the `AgentRow` entry (about line 15950-16010) |
| `PromptHint` | **The hint text, not the mode label.** `hint` is "the dim hint line under the prompt (`? for shortcuts`, `esc to interrupt`, the pills)". "A hook rewrites `hint`, drawn in the line's place, sets `tail`, or draws its own tree." On the terminal, "before any [answer], the permission mode alone". The wiki (2.1.310) measured the label width and says the label is drawn before the hint and is on no event. | the `PromptHint` entry (about line 15606) |
| `SessionMode` | The dim mode labels at the footer's **right** (`focus`, `memory paused`): can be filtered out. Not the permission mode. | about line 15578 |

**(b) Can the mode label ("⏵⏵ bypass permissions on") be hidden?** **No surface found in 2.1.337.** `PromptHint.hint` does not include it (wiki fact, 2.1.310, and the d.ts "the permission mode alone" remark), and `SessionMode` lists other labels. The existing `session-cards` mod works around it: `hooks/register.tsx:1233` measures the label (`MODE_LABEL`) and pads for it, which shows it can read its width but not remove it. The binary's footer component takes `suppressHint` and `suppressHintExceptStatusline`; no mod or setting reaches them (not traced).

**(c) Does any surface or setting move the prompt input to the bottom of the screen?** **No.** The d.ts has `AbovePrompt`, `BesidePrompt` (cells beside the prompt), `Placed`, `Pane` (including `placement: "full"`, CHANGELOG 2.1.334: a pane that fills the terminal in fullscreen until Esc), `Underlay`. None positions the prompt itself. The `tui` setting (fullscreen) fixes the input to the bottom area, with the footer below it. `AbovePrompt` says that in fullscreen "the bottom slot ... is capped at half the terminal's rows, the prompt's included", which confirms the prompt belongs to a bottom slot that also holds the footer.

Also: the mod API's `$.ui.status(text)` "Pins `text` as this plugin's status line under the prompt, beside the engine's own pinned notices" (d.ts line 3370), which adds rows rather than removing them.

## 6. Options for the owner, by how fully they meet the ask

1. **Fullscreen plus the mod and settings, accepted as partial (best fit available now).** Marshell could ship the mod itself: `claude --help` (2.1.337) lists `--plugin-dir <path>` ("Load a plugin from a directory or .zip for this session only") and `--settings <file-or-json>`, so a per-session launch needs no edit to `~/.claude`. Whether `--plugin-dir` loads a mod's hooks the same as an installed plugin is not probed. Keep `tui: fullscreen`; hide the status line (empty `StatusLine` Box, or Marshell's bridge printing nothing); hide subagent rows with `AgentRow isHidden`. Remaining under the prompt: the hint row with the mode label, the `main` row, possibly one blank status row. Meets the status line and most of the agents list; not the mode line, not "very bottom".
2. **Show the same facts in Marshell's own status bar and prompt line, and hide the harness's.** The status bar already designs the strip; making it live (`statusBar` on, fed by the chain data) lets the harness status line be blanked at the bridge with no loss. Still leaves the mode hint row and a duplicate input unless the Marshell prompt line also becomes the real input (a large change; see section 4).
3. **Clip rows in the terminal host: not recommended.** Unsafe (section 3); hides dialogs.
4. **Ask the vendor.** A footer-hiding option for the mode line or a `main`-row toggle does not exist in 2.1.337; an issue on github.com/anthropics/claude-code would be the route. Not searched in the issue tracker.

For Codex: `tui.status_line = null` (or `-c` on launch) and `--no-alt-screen`/`tui.alternate_screen`. For agy: `statusLine.enabled=false`, `hideActiveItems=true` and `altScreenMode`, all settable per launch with `--settings`. Neither shows a way to hide a mode label.

## Where this changes earlier notes

- `antigravity-notes/05-ui-design-and-brand.md:22` ("statusline capability is false") stays contradicted; the README already says so.
- The wiki line "AgentRow ... a surface for the agent list under the prompt" holds, with two limits added here: it is not raised for `main`, a workflow row or the idle summary, and `isHidden` removes the row from its count and keys as well.
- The wiki's 2.1.310 claim that `PromptHint` leaves out the mode label still holds in 2.1.337 by the d.ts remark; not re-probed live.

## Not found or not done

- A live look at how fullscreen draws a blank status row (no session was started).
- Where `suppressHint` is set in 2.1.337 (minified).
- Which version added `AgentRow` and the `StatusLine` hook: the changelog has no line naming either (searched `AgentRow`, `StatusLine`, `isHidden`).
- Codex's default footer content and valid `tui.status_line` ids; agy settings checked against its binary.
- Scratch note: the brief names a scratch folder under the session's scratchpad; the notes guard allows only `<tmp>\marshell-scout\`. The only scratch files are `cl.md` (a CHANGELOG copy) and `hdr.txt` in the brief's folder, written by `curl`/shell, not Write.
