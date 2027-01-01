# Claude Code's and Codex CLI's own highlight with copy-on-select off (#791)

- **Date:** 2027-01-01, about 18:20 to 18:40 local time.
- **Question:** what each harness's own highlight does when its "copy on select" is off. A design question on #791; nothing is built from this note.
- **Build:** the dev app of another live check (`needs-you-762-785`) under `pnpm tauri dev`, on Windows 11. Claude Code 2.1.358 (Sonnet 5.6, fullscreen), Codex CLI 0.180.0 (GPT-6 Luna, `--no-daemon`), both in signed-in test homes.
- **Set-up:** StackADE's "Mouse copies and pastes" on throughout, so a plain drag goes to the harness. Claude Code's setting was changed by `/config` ("Copy on select"); Codex was started with `-c 'tui.copy_on_select="never"'`. New tabs only.
- **How it was driven:** the webview over CDP. Drags, Shift+drags and right-clicks were synthetic DOM mouse events; keys went through CDP. Highlights were read from xterm's buffer and from screenshots. The clipboard was compared with the check's own markers only. Nothing was tried with a real mouse.

## Points 1 to 4, setting off

| Point | Claude Code | Codex CLI |
| --- | --- | --- |
| 1. Letting go of a drag, transcript and typing box | Nothing copied, highlight stays. The footer adds "ctrl+c to copy". | Nothing copied, highlight stays. Footer: "ctrl+c copy · enter copy & follow · esc clear" (transcript). |
| 2. Ctrl+C on the highlight, idle or while a turn runs, both places | Copies, highlight goes, turn goes on, typed text stays. | Copies, highlight goes, turn goes on, typed text stays. |
| 3. While a long answer arrives | The highlight goes with its words and the screen is **not** held. | The screen **is** held ("New activity"), the highlight stays on its words. |
| 4. Right-click (StackADE pastes) | Pastes; Claude's highlight stays, in both places. In the box the paste goes in at the cursor and replaces nothing. | Transcript: pastes, the highlight goes. Typing box: the paste **replaces the highlighted text**, and the highlight goes. |

A drag ends one cell differently: Codex leaves out the cell the button is let go on.

### Ctrl+C again, with no highlight

| State | Claude Code | Codex CLI |
| --- | --- | --- |
| Idle, empty box | "ctrl+c again to exit" | **Quits at once** |
| Idle, text in the box | Clears the text, "ctrl+c again to exit" | Clears the text |
| Turn running, empty box | Not tried | Interrupts the turn |
| Turn running, text in the box | Interrupts the turn, the text stays | Clears the text, the turn goes on |

## Point 3 in detail

- **Claude Code** showed a long plain-text answer only when it was complete, highlight or not, so the test used turns of many short rounds (a line, then `sleep 4`). The screen kept scrolling and the highlight moved up with its words, with the setting off and on. With it off, after the highlighted line had left the top of the screen, Ctrl+C still copied it. Nothing changes when the turn ends or the highlight is cleared.
- **Codex** held the screen with the setting off and on (`auto`), with one continuous 150 to 200 paragraph answer. It still held it after the turn ended. Ctrl+C (copy) or Esc removed the highlight and the screen stayed where it was; Enter or Esc again then went to the latest text. A highlight in the typing box did not hold the screen.
- With the setting on, both copied on release and **kept** the highlight. Codex has a key `tui.copy_on_select_clear_selection` (default `false`, from its config schema) that clears a transcript highlight after such a copy; not tried.

## Point 5: colours

StackADE's light theme was set on the page (`data-theme`), not saved; the light harness tabs were new ones. Pixels from screenshots.

| Highlight | Dark: plain background `#242424` | Dark: typing box | Light: plain background `#F6F5F3` | Light: typing box |
| --- | --- | --- | --- | --- |
| Claude Code | `#194C7F`, text `#E5E5E5` | box has no fill: same | `#BFDCFF`, text `#1C1917` | box has no fill: same |
| Codex CLI | reverse video: `#E5E5E5`, text `#242424` | on its `#3E3E3E` fill: `#E5E5E5`, text the fill's colour | `#1C1917`, text `#F6F5F3` | on its `#ECEBE9` fill: `#1C1917`, text `#ECEBE9` |
| StackADE's own | `#3A3A3A` | on Claude's box `#3A3A3A`; on Codex's fill **`#3C3C3C` on `#3E3E3E`** | `#D6D3D1` | on Claude's box `#D6D3D1`; on Codex's fill `#E1DFDD` on `#ECEBE9` |

StackADE's highlight keeps the text's own colours. Codex draws its box with a fill only when it learned the terminal's background at its start; some tabs started out of sight showed rules instead.

**A colour setting:**

- **Claude Code:** from its docs (`code.claude.com/docs/en/terminal-config`), not tried: a custom theme (`/theme`, "New custom theme…", or `~/.claude/themes/*.json`) can override `selectionBg`, the "background of text selected with the mouse", fullscreen only. A custom theme has one fixed `base` preset, so it probably cannot also be "Auto (match terminal)" (inferred). `/theme` was opened and shows the presets and that entry.
- **Codex:** none found. `/theme` chooses a syntax theme only, `--help` names nothing, and the config schema at `rust-v0.180.0` has no selection or highlight colour. The composer's source draws the selection reversed.

## Point 6: a running tab and a changed setting

- **Claude Code takes it up at once.** A second tab, started before the change, stopped copying on release straight after `/config` in the first: before any turn, after `/clear`, and after a turn. Turning it back on in the first tab also reached the second at once.
- **Codex does not until a new chat.** With `copy_on_select = "never"` added under `[tui]` in `config.toml`, a running tab still copied on release, also after another turn. After `/clear` it did not copy.

## Antigravity (docs only)

`antigravity.google/docs/cli/settings`: the default rendering is inline for the conversation, and inline mode "does not capture mouse inputs". Full-screen views such as the diff viewer still open in the alternate screen, and its changelog gives some of them mouse selection. Not run.

## What speaks against leaving the highlight to the harness

- The two behave differently: Codex holds the screen and stays held after the highlight is gone; Claude Code does not.
- The Ctrl+C after a copy is not harmless: at an idle, empty Codex it quits the CLI.
- A right-click paste replaces a highlight in Codex's box, not in Claude Code's, and leaves Claude Code's highlight standing.
- The colours differ between the two and from StackADE's, and only Claude Code has a documented way to change one.

In favour: both highlights are plain to see, including on Codex's dark box, where StackADE's can hardly be seen.

## Not tried

A real mouse or keyboard; Claude Code in its inline rendering; Codex's shared daemon; a `selectionBg` override; high contrast and forced colors.
