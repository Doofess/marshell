# Each harness's own copy-on-select setting

Date: 2026-12-31. Question: for StackADE's one switch "Mouse copies and pastes", which harnesses have their own setting for copying a mouse highlight on release (and for right-click paste), how a highlight is copied with it off, whether a running session picks up a change, who else writes the file, and whether it can be set for one launch.

Versions on this PC: Claude Code 2.1.358, Codex CLI 0.180.0, Antigravity CLI (`agy`) 1.6.7, Grok Build 1.0.70. No session was started and nothing was sent to a harness. No real config file or credential was opened. Downloads of changelogs and sources stayed in the session's scratchpad.

## Answer first

Claude Code, Codex, Antigravity, Kimi, Copilot, Amp and opencode each have such a setting. They differ in file, values and reach, so one switch needs one writer per harness. Of the three researched in full, Codex (`-c`) and Antigravity (`--settings`) can take it for one launch. **Claude Code cannot**: its key is read only from `~/.claude.json`, a file its own sessions also rewrite. Among the others, opencode V1 has an environment variable and Amp can swap its whole settings file; Copilot and Kimi were not checked for a per-launch route.

| Harness | Setting | Off: Ctrl+C copies | Running sessions see a file edit | Per launch |
| :- | :- | :- | :- | :- |
| Claude Code | `copyOnSelect` in `~/.claude.json` | yes (documented, not tried) | unknown, probably no | no |
| Codex CLI | `tui.copy_on_select = "never"` in `~/.codex/config.toml` | yes (source) | no, until a reload point (source) | yes, `-c` (deprecated) |
| Antigravity CLI | `copyOnSelect` in `~/.gemini/antigravity-cli/settings.json` | prompt box yes; artifact viewer no; conversation unknown | unknown | yes, `--settings` |
| DeepSeek `dsh` | none: no terminal UI ships | not applicable | not applicable | not applicable |

Recognised harnesses (name only):

| Harness | Copy-on-select setting |
| :- | :- |
| Kimi Code | `copy_on_select` in `~/.kimi-code/tui.toml` |
| GitHub Copilot | `copyOnSelect` in `~/.copilot/settings.json` |
| Amp | `amp.terminal.copyOnSelect` in `%USERPROFILE%\.config\amp\settings.json` |
| opencode | V1: `OPENCODE_EXPERIMENTAL_DISABLE_COPY_ON_SELECT`. V2: `terminal.copy` in `~/.config/opencode/cli.json` |
| Grok Build | none found |
| Qwen Code | none found |
| Crush | none found |
| Aider | none found |
| Cursor CLI | not found: its docs could not be read |

**Where this changes `2026-12-07-right-click-paste.md`:** it says it found no Antigravity mouse option. `copyOnSelect` has existed since `agy` 1.1.8. It still holds that Antigravity has no right-click paste setting that I could find.

**Off by default on Windows already:** Copilot (`false` off macOS), opencode V1 and V2. Codex's default depends on the terminal it detects.

## Claude Code

- **Setting** (documented, https://code.claude.com/docs/en/settings-reference#copyonselect): `copyOnSelect`, boolean, default `true`, top level of `~/.claude.json`. "Claude Code ignores them anywhere else." In `/config` as **Copy on select** while fullscreen rendering is on. The key's first version was not found (the changelog shows copy-on-select itself by 2.1.83). This PC: the string `copyOnSelect` is in the 2.1.358 binary.
- **Ctrl+C with it off:** https://code.claude.com/docs/en/fullscreen#use-the-mouse says "press `Ctrl+Shift+c` to copy manually ... If you have a selection active, `Ctrl+c` copies instead of cancelling." https://code.claude.com/docs/en/keybindings lists only Ctrl+Shift+C / Cmd+C for `selection:copy`, and lists Ctrl+C as reserved and hardcoded. My reading: both are right, Ctrl+C's copy is hardcoded and so not a rebindable binding. The changelog supports it: 2.1.181 fixes Ctrl+C overwriting the clipboard "with the app's prior selection", and 2.1.304 fixes Ctrl+C in the agents view "clearing a text selection without copying it". This PC's binary holds bytecode and string tables, not readable source, so it did **not** settle it.
- **Running session:** unknown. The docs say `~/.claude.json` is "Read at session start for your preferences and MCP servers" (https://code.claude.com/docs/en/claude-directory), and the documented hot reload names settings files only (https://code.claude.com/docs/en/settings#when-edits-take-effect). The binary has a `CLAUDE_CODE_CONFIG_WATCH_EVENTS` name and config-change telemetry names, which I could not interpret.
- **Right-click paste:** no setting found in the settings reference, env-var list or changelog (unchanged from 2026-12-07).
- **Who writes the file:**
  - Claude Code itself, from every session (`/config`, folder trust, MCP servers, per-project state), and Claude Desktop (changelog 2.1.352). It copies earlier versions to `~/.claude/backups/` when it rewrites the file (documented).
  - There is a lock: `claude mcp add` and `remove` wait 10 to 20 s for it, then give up without writing (https://code.claude.com/docs/en/errors#mcp-server-was-not-saved-or-removed; `CLAUDE_CODE_CONFIG_LOCK_WAIT_MS`, 2.1.318+). The lock's mechanism is not documented, so another program cannot join it from the docs alone.
  - Lost-write history: 2.1.259 "Fixed concurrent sessions silently reverting each other's `~/.claude.json` changes"; 2.1.329 fixed a reset to defaults; 2.1.332 fixed a false "corrupted" report mid-save.
  - Whether unknown keys or another program's concurrent edit survive: not found.
- **Per launch:** no. `claude --help` has `--settings <file-or-json>`, but global config keys are ignored there (documented). No environment variable for copy-on-select was found in the env-var docs or the binary. `CLAUDE_CODE_DISABLE_MOUSE=1` is a different switch: it turns mouse tracking off entirely, so StackADE's own terminal handles the highlight, and click, wheel and link clicks inside Claude Code are lost.
- **More than one file:** `CLAUDE_CONFIG_DIR` moves `.claude.json` (documented). StackADE reads that variable, and I found no place where it sets it (grep of `crates/` and `src/`). A launch profile carries its own environment variables (`env`, `crates/core/src/agents/presets.rs`), so a tab's `.claude.json` can differ from the default one.

## Codex CLI

Source read at tag `rust-v0.180.0` (https://github.com/openai/codex/tree/rust-v0.180.0/codex-rs).

- **Setting:** `[tui] copy_on_select`, values `auto` (default), `always`, `never` (`config/src/types.rs`). **Not `off`**, unlike `right_click_paste`. In the release notes since 0.158.0 (see 2026-12-07).
- **What `auto` means** (`config/src/types.rs`, `tui/src/terminal_capabilities.rs`): copy on release, except in terminals known to forward their copy key (Ghostty 1.2+, Kitty on macOS, Windows Terminal, VS Code on Windows). StackADE removes `WT_SESSION` from its sessions (`crates/core/src/pty/session.rs`, `HOST_TERMINAL_MARKERS`), so `auto` should resolve to copying, unless StackADE inherits a `TERM_PROGRAM` (for example when started from VS Code's terminal). Inferred, not tried.
- **Ctrl+C with a highlight:** copies. `tui/src/text_selection.rs` `is_copy_key` takes Ctrl+C, Ctrl+Shift+C, Cmd+C and Ctrl+Insert; with a selection the transcript owns the key (`transcript_view/input.rs`, `owns_interaction_key`), and the composer treats it as a copy request. Not tried.
- **Running session:** I found no file watcher or config-changed notification for `config.toml` in the TUI sources (`tui/src/app*`, `chatwidget*`, `config_panel*`; the app server's own sources were not read). `refresh_in_memory_config_from_disk` runs on fork, resume, starting a side conversation and after an external-agent config import (callers), and per a test on starting a new thread. Once reloaded, the new value applies to the live view (`app/owned_transcript.rs`).
- **Right-click paste:** `[tui] right_click_paste`, `auto` (default), `on`, `off`, since 0.158.0. `auto` covers Windows, WSL and Linux, except over SSH, in inline mode, where the terminal owns paste, and in an unidentified WSL terminal (`app/right_click_paste.rs`).
- **Who writes the file:** Codex itself (`core/src/config/edit.rs`): reads the file afresh, edits it with `toml_edit` (keeps comments and unknown keys), then writes a temporary file and renames it over the old one (`utils/path-utils`), following symlinks. I found no lock there, so a write between its read and its rename is lost.
- **Per launch:** `-c tui.copy_on_select="never"` and `-c tui.right_click_paste="off"`. Both names are in the accepted list (`utils/cli/src/legacy_fields.rs`), and an unknown key is an error. **This PC:** `codex --help` calls `-c` "Deprecated. Override a legacy configuration key.", so it may go.

## Antigravity CLI

- **Setting:** `copyOnSelect`, boolean, default on, in `~/.gemini/antigravity-cli/settings.json` (https://www.antigravity.google/docs/cli/settings). Added in 1.1.8 (https://github.com/google-antigravity/antigravity-cli/blob/main/CHANGELOG.md): it "controls whether releasing a mouse text-selection auto-copies it ... in the TUI's altscreen rendering mode". This PC: the key and the label "Copy on Select" are in the 1.6.7 binary.
- **Where it matters:** only where `agy` captures the mouse. In inline mode the docs say it "does not capture mouse inputs", so StackADE's terminal handles the highlight. `altScreenMode` picks the mode.
- **Ctrl+C with it off** (changelog):
  - Artifact viewer (1.2.11): the viewer stops capturing the mouse, "so your terminal's own selection and copy shortcut work, and `Ctrl+C` goes back to interrupting or exiting".
  - Prompt box in full screen (1.5.17): "`Ctrl+C` copy, and `Ctrl+X` cut without overwriting your clipboard on release".
  - Conversation in full screen: not found.
- **Running session:** unknown. The docs say settings are read at startup. 1.6.4 says standalone daemons reload external `settings.json` edits on read, but that entry is about the `model` key.
- **Right-click paste:** no setting or behaviour found (changelog; a search of the binary for `rightClickPaste` and `right_click_paste` found nothing).
- **Who writes the file:** `agy` (`/config`, permission rules, model picks, Remote Control). Changelog: unknown fields preserved (1.0.7); no rewrite of a valid file at startup, formatting and unknown fields kept, atomic write through symlinks (1.5.32); no overwrite when the file cannot be read (1.6.1); a fix for a save writing back a block another session or edit had removed (1.6.7). No lock found. The settings docs page still says a valid file is rewritten at startup, which 1.5.32 says it fixed; I go with the changelog.
- **Per launch:** `--settings '{"copyOnSelect":false}'`. **This PC** `agy --help`: "Settings for this session only, never saved: a JSON object of settings.json keys, inline or as a file path". Present by 1.5.8 at the latest.

## DeepSeek `dsh`

An official harness exists: `@deepseek-ai/dsh` (npm, latest `0.4.0-rc.2`), https://github.com/deepseek-ai/deepseek-harness. It is not on this PC. Its shipped profiles are `web`, `headless`, `acp`, `sdk`, `sdk-preset`, `sdk-minimal`, `cua-mcp` (`packages/util/official-bundles/README.md`): no terminal UI, so no terminal mouse setting applies. Its CLI README mentions a `tui` profile "assuming" one is installed. Terminal front ends found by search are community projects and were not examined.

## Recognised harnesses

- **Kimi Code** (https://github.com/MoonshotAI/kimi-code/blob/main/docs/en/configuration/config-files.md): `copy_on_select`, boolean, default `true`, "Fullscreen mode only"; with `false`, Ctrl+C copies. File `~/.kimi-code/tui.toml` (`KIMI_CODE_HOME` moves it). Applies on the next start or on `/reload-tui`.
- **Copilot CLI** (https://docs.github.com/en/copilot/reference/copilot-cli-reference/cli-config-dir-reference): `copyOnSelect`, default `true` on macOS, `false` elsewhere. Added as `copy_on_select` in 0.0.422 (https://github.com/github/copilot-cli/blob/main/changelog.md).
- **Amp** (https://ampcode.com/docs/cli/settings): `amp.terminal.copyOnSelect`, default true; with `false`, "Press Ctrl+C to copy an active transcript selection manually". `--settings-file <path>` swaps the whole user settings file, not one key.
- **opencode:** V1 (npm `opencode-ai` 1.19.6, branch `v1`, `packages/core/src/flag/flag.ts`): the environment variable only, on by default on Windows, so copy-on-select is off there. V2 (`@opencode/cli` 2.7.0): `terminal.copy` = `manual`, `select`, `primary` or `both`, default `manual` on Windows, in `~/.config/opencode/cli.json`; "Valid edits reload while the TUI is running" (https://github.com/anomalyco/opencode/blob/dev/services/site/src/docs/content/cli/config.mdx).
- **Grok Build:** `ui.keep_text_selection` (`flash`, `hold`, `word_select`) is about the highlight, not copying. No copy-on-select key in the shipped user guide (`~/.grok/docs/user-guide`, this PC) or in the binary's strings.
- **Qwen Code** (`docs/users/configuration/settings.md` in QwenLM/qwen-code): a drag is "copied on release"; only `ui.mouseTracking`, which turns all in-app mouse handling off.
- **Crush** (`schema.json` in charmbracelet/crush): only `options.tui.mouse`, all mouse capture.
- **Aider** (https://aider.chat/docs/config/options.html): no such option.
- **Cursor CLI:** not found. From this PC, `cursor.com/docs/cli/reference/configuration.md` and `.../cli/changelog.md` redirected to Grok Build's pages, and a web search showed no such key.

## Harnesses in WSL

A harness in a WSL distro reads the files under its own Linux home, so a write to the Windows file does not reach it (inference from the paths above).

## Only a try with the real program can settle

- Claude Code: that Ctrl+C copies with `copyOnSelect` false, and whether a running session sees an edit of `~/.claude.json`.
- Claude Code: whether an added or changed key survives its next save.
- Codex: what `auto` resolves to inside StackADE; that `-c` still takes effect and whether it warns.
- Antigravity: Ctrl+C on a highlighted conversation in full screen with the setting off; whether a running session sees an edit.
- All: that Ctrl+C typed in StackADE's terminal reaches the harness while its own highlight is up.
