# Fork from here: which message a spot on Claude Code's screen belongs to

- Date: 2026-12-31. For issue #726. Claude Code only.
- Question: with a mod (a plugin with render hooks, like better-tui), how can StackADE learn which message of the conversation a clicked or highlighted spot in the terminal belongs to?
- Version: Claude Code 2.1.358, Windows 11 Pro 26300 (**this PC**).
- Marks: **observed** = a session here showed it; **read** = the mod API's declarations that 2.1.358 writes (`index.d.ts`) or Claude Code's docs; **inferred** = my reasoning, not tried.
- Adds to `2026-12-31-fork-from-here.md` (branch `research-fork-from-here`). It does not change its findings.

## Answer

**Ask the mod what is highlighted.** `$.ui.selection()` returns the highlighted text and the `requestId` of the row it lies in, and that id leads to a line of the conversation file for replies, prompts and tool rows. The mod can be triggered by a typed command or by a key. F9 worked: it reached the mod, left a half-typed prompt alone and put nothing on screen.

Weak points:

- It needs a highlight. Right-click raises nothing in a mod.
- The answer can be **stale**: after a plain click elsewhere removed the highlight, the mod still got the old one. So the mod should return the text with the id, and StackADE should check that text against the row under the pointer (inferred).
- It works only with the mod, and only in the fullscreen renderer (read: `undefined` with fullscreen off).

| Way | Verdict | What the person notices | For better-tui alone |
| --- | --- | --- | --- |
| A. Highlight, then `$.ui.selection()` on a command or key | **Works** | The highlight goes away when the key or command runs | Yes, as a "fork from the highlight" command (the fork itself by a mod: not probed) |
| B. A hidden link per row, holding the id | Works, with visible side effects | Underline and an address popup on hover; braille blanks in some copies | No: it serves only a terminal that reads it |
| C. A mouse event or context menu in the mod | **Doesn't** | - | - |
| D. No mod: `MessageDisplay` hook adds a mark | Partly: replies only, and its id is not the file's | A blank cell before the reply text, a web-link hover | Not a mod |
| E. No mod: match the highlighted or clicked text against the conversation file | **Unknown** (not probed) | Nothing | Not a mod |

## Method

- Headless pseudo-terminal (no window), 100x40 and 60x40, interactive Haiku sessions, low effort, `CLAUDE_CONFIG_DIR` = the signed-in test profile, `--setting-sources project,local`, settings by `--settings` (fullscreen, dark), `FORCE_HYPERLINK=1`, a probe mod by `--plugin-dir`, mouse and keys written into the terminal.
- `SSH_CONNECTION` was set in the runs with mouse selection, so a copy left as OSC 52 into the pseudo-terminal and not through the clipboard. The clipboard's sequence number did not change in any run.
- One run had no mod and logging hooks. Probe files: `%TEMP%\claude\s\567758631259\scratchpad\fork-spot\`.

## 1. The `requestId` when a row is drawn (all observed)

| Row | `requestId` | In the conversation file |
| --- | --- | --- |
| Reply text | a UUID | the `uuid` of that block's `assistant` line |
| The person's prompt | `placeholder` first, then a UUID | the `uuid` of the `user` line |
| Tool row in ctrl+o (`ToolUse`, `ToolResult`) | `toolu_...` | the `id` of the `tool_use` block, not a line's `uuid` |
| Folded tool row (`ToolGroup`) | `collapsed-<uuid>`; before the line is kept, `collapsed-toolu_...000000000000` | the `uuid` of the `tool_use` line after the prefix; `props.calls[]` lists the `tool_use_id`s |
| The `Baked for 5s` line | a UUID | the `system` `turn_duration` line |

- **Per block, not per reply.** One turn with text, a tool, text, a tool and text gave three reply ids. Five paragraphs in one block are one row with one id.
- **After `--resume`:** the same ids. **ctrl+o:** replies keep their id; tool rows are drawn by `tool_use_id`.
- **While streaming:** no reply text was on screen and no render hook ran until the block was in the file (`session.append` a few ms before the first draw). Only the spinner showed for 7 to 28 s, with `prefersReducedMotion` on and off, with and without `SSH_CONNECTION`. So here there was nothing to point at. Whether a real terminal draws a preview is not established (read: the `CodeBlock` declaration speaks of one).
- **Pinned prompt header:** a selection on screen row 0, the prompt kept at the top while scrolled, had no id.
- Not observed: a summary row (`isSummary`), a subagent's rows, a group of several calls, rows after a compaction.
- To cut after a folded row, take the last `tool_result` line of its calls, not the `tool_use` line (inferred; the fork probe note says a cut between them shows the call as interrupted).

## 2. Carrying the id to the terminal

Probe: the mod returned `next(e)`'s drawing inside a `Box`, with an absolutely placed `<Link href="stackade-msg:<requestId>">` over it.

**Observed:**

- `next(e)`'s own drawing **allows** this. The reply looked as before. It does not allow a link on the text itself: `next(e)` is an opaque node, and a `Link`'s children are text only (read).
- The terminal got an OSC 8 hyperlink with the full custom address and an `id=u-...` of Claude Code's own on those cells.
- A blank label is refused (`Link label is blank`, and the hook is skipped with a row in the transcript). U+2800 (the empty braille pattern) is accepted and draws blank.
- Three placements:
  - **Two cells on the block's blank top row:** survived a redraw, scrolling and a resize to 60 columns. On a partly scrolled block the mark sat on the first visible row. So the nearest mark above a clicked row names it (inferred as a method).
  - **One cell on every row** (column 0, `onScreen.of` rows): every row marked, but it hides the `●` and `❯` glyphs.
  - **A `●` drawn over the bullet:** the block's address on the bullet. As probed it also covered the prompt's `❯`, because the probe did not tell rows apart.
- **Hover:** Claude Code underlines the marked cells and pops up the address over the transcript.
- **Copy:** a selection that took in the marked top row copied `⠀⠀\n` before the text. A two-line selection starting at column 0 with every row marked copied no braille.
- **Click:** a plain click on a mark changed nothing on screen. The probe's job was limited to one process, so what Claude Code would have started is unknown.

**Read:** without hyperlink support, a `Link` draws its text and then the address (also `2026-12-26-mod-detects-hyperlink-support-2.1.358.md` in agent-wiki). The mod would have to check that first, or the address prints on screen.

A mod's own drawing of a whole reply was not tried as a carrier: the agent-wiki notes show it changes the copied text and silences other plugins' hooks.

## 3. Asking the mod

### The highlight (observed)

- `$.ui.selection()` gave `{ text, requestId }` for a reply, a prompt, a folded tool row, a ctrl+o `Bash(...)` row and its result, and the duration line.
- A selection across two rows gave the text and **no** `requestId`.
- It still answered after a typed `/forkhere` (registered with `immediate: true`) and after the F9 key, although both take the highlight down. A command that returns `{}` added no row to the conversation file.
- After a plain click elsewhere it still answered with the old selection. After the next prompt ran, it answered nothing.

### The pointer (observed and read)

- A right-click on a reply (SGR button 2) raised no `ContextMenu` event. Read: `ContextMenu` is "Raised on the desktop surface only". `ui.pointer` is for a desktop or mobile backdrop only.
- No mod event gives the pointer's place over the transcript. A `Client` element gets pointer events over its own cells only (read; not probed).
- A terminal can make a highlight itself by sending a drag (that is how the probe selected). Claude Code then copies it, over the person's clipboard unless "Copy on select" is off (read: fullscreen docs, https://code.claude.com/docs/en/fullscreen), and shows a toast (observed). Not recommended.

### What StackADE would send

| Sent | Half-typed prompt | Permission prompt | Turn running | ctrl+o view |
| --- | --- | --- | --- | --- |
| F9 (`ESC [20~`), mod takes it in `ui.key` | untouched (observed) | mod not asked, dialog unchanged (observed) | mod asked (observed) | **mod not asked** (observed) |
| `/forkhere` + Enter | would be appended to the draft and sent as a prompt (inferred) | would go into the dialog (inferred) | runs at once if `immediate` (read) | not tried |

- With no mod, F9 left a half-typed draft as it was (observed). So sending it to a tab without the mod did no harm in that state.
- F13, F20 and a kitty-protocol sequence raised no `ui.key` event (observed).
- `ui.key` is never raised for a bound chord, nor under the engine's own dialogs and menus (read). A person who binds F9 would take it from the mod.
- A person can bind their own chord to `command:<name>` in `keybindings.json` (read: https://code.claude.com/docs/en/keybindings). Not probed: it is a setting.
- **The answer back:** StackADE cannot get it from the screen. The mod can write a file (observed: the probe's log). A way that does not tie better-tui to StackADE, such as writing only where an environment variable points, is a design choice and was not probed. No answer in time means no mod or no highlight: show the list of messages, the fallback in #726.

## 4. Without a mod

Hooks passed by `--settings`, one run (all observed):

| Hook | Ids it reports | Against the conversation file |
| --- | --- | --- |
| `UserPromptSubmit` | `prompt_id`, with the prompt | equals `promptId` on the turn's `user` lines, not a `uuid` |
| `PreToolUse` | `tool_use_id`, `prompt_id` | equals the `tool_use` block's `id` |
| `Stop` | `prompt_id`, `last_assistant_message` | no message id |
| `MessageDisplay` | `turn_id`, `message_id`, `delta` | `message_id` is **not** in the file (`f6545f4e...` against the line's `1cbe8f4d...`) |

- `MessageDisplay` can replace the drawn text (`displayContent`). Adding `[⠀](https://mark.invalid/<message_id>) ` to the first batch gave a hyperlink on screen, at the cost of one blank cell and a space before the reply text. The stored message is untouched; verbose mode shows the original (read: https://code.claude.com/docs/en/hooks). StackADE would tie `message_id` to a line by matching the `delta` texts (inferred). Replies only; prompts and tool rows are never passed to it (read). Not seen after `--resume`.
- Nothing Claude Code drew by itself carried a message id.
- **Text matching** (not probed): StackADE reads the clicked row from its own screen buffer and finds it in the conversation file. It needs no mod and no change on screen. It is weak where the drawn text differs from the stored Markdown, where a tool row is folded, and where the same text occurs twice.

## Not known

- Whether a mod alone can write the cut copy and switch to it.
- A real terminal window: streaming preview, F9, hover.
- F9 under a question, a menu or a search (read: not raised there).
- The `requestId` of a summary row, a subagent's rows and a multi-call group.

## Left in the test profile

No setting was changed and nothing deleted. A trust entry and history lines for the probe's project folder, and under `projects\...-fork-spot-proj\` three conversations (`7a1c0f10-5b1e-4c55-9b2e-000000000001`, `...0005`, `...0006`) and an empty `memory` folder. No process of the probe is left running.
