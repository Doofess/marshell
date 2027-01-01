# Antigravity CLI: no extension point reaches the highlight or copying (#811)

- **Date:** 2027-01-01.
- **Question:** does Antigravity CLI 1.6.7, or newer, have an extension point that lets a program outside or inside it control its mouse highlight or copying in full screen (`altScreenMode`)? Wanted: with copy on letting go off, the highlight stays, moves with its words, and Ctrl+C copies it.
- **Version:** 1.6.7 on this PC (`agy --version`). It is also the newest: `latest.cli` 1.6.7 of 2026-12-31 in https://antigravity.google/api/releases.json, and the newest GitHub release.
- **How:** vendor docs, changelog and issue tracker; `--version`, `--help` and strings of the installed program. **No session was started; nothing below was tried live.** The behaviour itself was tried in `2027-01-01-antigravity-highlight-ctrlc.md` (commit `cffb3afc`).
- **Reads:** *this PC*, *documented* (URL), *binary* (strings in `agy.exe` 1.6.7), *inferred*. `D` below is `https://antigravity.google/docs`.

## Answer first

**No.** No hook, plugin, skill, MCP server, mod, script, key binding or setting reaches the TUI's mouse, highlight or clipboard. There is no mod system for the CLI (one is asked for, issue #1334, open). Nothing newer than 1.6.7 exists.

What is left is outside Antigravity:

1. **Inline mode** (its own default): the terminal keeps the mouse, so StackADE's highlight is the highlight. Supported and documented.
2. **Full screen kept:** StackADE, as the terminal, could hold back the button release, so that Antigravity still counts the drag as running, and send it on Ctrl+C. An idea from the documented behaviour, **untried**, with open risks.

Searching the tracker found no report of the highlight vanishing with `copyOnSelect` off.

## 1. Extension points

| Looked at | Finding | Source |
| :- | :- | :- |
| Hooks (`hooks.json`) | Six events: `SessionStart`, `PreToolUse`, `PostToolUse`, `PreInvocation`, `PostInvocation`, `Stop`. Their answers change the agent only: `injectSteps`, `decision`, `reason`, `overwrite`, `permissionOverrides`, `overwriteResult`, `terminationBehavior`. No input, key, mouse, selection or screen event | D/hooks/ |
| Plugins | Skills, MCP servers, agents, rules, hooks; sidecars and themes in the desktop App only. No TUI code | D/plugins/, D/build-plugins/ |
| Agent Plugins (1.0.0, 1.1.0) | Same parts. Portable hooks (1.1.0, adds `UserPromptSubmit`) are listed for the App, not the CLI | D/build-plugins/ |
| Skills | Instructions and scripts for the model | D/skills/ |
| Extensions | "UI extensions" (App changelog v2.22.0) are side-panel pages of the App. "IDE extensions" are editor hosts of the agent, not add-ons of the CLI | D/changelog/, D/ide/extensions/ |
| MCP and its UI part | MCP Apps render in the App. The CLI connects with "no iframe rendering" and reads plain text | D/mcp-apps/ |
| Generative UI | App only: "The Antigravity CLI ... can't display widgets" | D/commands/generative-ui/ |
| Sidecars | "The Antigravity CLI doesn't run sidecars" | D/sidecars/ |
| Status line, title | A command gets session JSON and prints text. Status line: lines under the prompt, ANSI colour. Title: control characters are removed. Neither is told of a selection, and neither can send anything back | D/cli/statusline/, D/cli/commands/title/ |
| Themes | Colour roles only, none for selection. `accent` is described as including "active selections"; the live check saw palette 4 and 15 | D/themes/ |
| `--settings` | JSON of `settings.json` keys "for this session only, never saved". A way to set the mode or `copyOnSelect` per launch, not a way in | this PC (`--help`); D/settings/ |

**Driving or drawing it from outside:**

| Way | What it is | For this problem | Source |
| :- | :- | :- | :- |
| `agy acp` | JSON-RPC over stdio; the client draws the conversation, tool calls, diffs, permissions | StackADE would own selection and copying, in its own panel **instead of** the TUI. A resumed session is not replayed | D/ide/extensions/acp/ |
| `-p` with `stream-json` in and out | NDJSON turns and steps | same, headless | D/cli/headless/ |
| `agy --hub` (1.6.0+) | The binary serves a web UI on `localhost:4400`, token in the URL | Ordinary browser selection. Refuses the TUI's session flags and the shared server, so it is a separate host, not a view of the running tab | D/cli/hub/; this PC (`--help`) |
| Remote Control (`--remote-control`, `/remote-control`) | Mirrors a running TUI session into a web UI at antigravity.google.com, both live | Ordinary browser selection beside the terminal. Goes through Google's service, needs an eligible account and a browser sign-in | D/remote-control/ |
| `transcriptPath`, `transcript_path` | JSONL of the conversation, path given to hooks and the status line | A read-only text view StackADE could draw | D/hooks/, D/cli/statusline/ |

## 2. Mods, scripts, UI extensions

- **Not found.** Searched the docs index (`llms.txt`), the full changelog for "mods" and "UI extensions", and the binary for `mods.json`, `tui_extension`, `uiExtension`, `TuiPlugin`, and the import paths of embeddable interpreters (goja, yaegi, gopher-lua, wazero, starlark, v8go): no match. Absence of a string does not prove absence.
- **Asked for:** https://github.com/google-antigravity/antigravity-cli/issues/1334, "In-Process Plugin Mods" (2026-10-24, open). No maintainer answer. A commenter says plugins can add only skills, MCP servers, subagents, rules and hooks.
- The environment variables seen in the binary (`AGY_CLI_*`, `ANTIGRAVITY_*`) name nothing for mouse, selection or UI code. `AGY_CLI_DISABLE_INPUT_MODE_REASSERT` exists; its effect is not documented.

## 3. Keys, and copying without the mouse

- **No bindable command** for selecting, copying, a copy mode or the mouse. The documented IDs are `cli.*`, `agent_view.*`, `prompt.*`, `edit.*` (paste, editor, undo, redo, yank), `view.*`, `subagent.*`, `swarm.*`, `voice.*`, `live.*`, `navigation.*` (scrolling: page, half page, top, bottom), `item.*`, `confirm.*`; Vim adds `vim.*` for the prompt (D/cli/reference/, D/cli/vim-editor-mode/). The binary showed no further ID for selection or copy.
- `cli.escape` (Esc, Ctrl+C), `cli.exit` and `cli.enter` cannot be disabled (D/settings/).
- **No keyboard selection in the conversation.** Vim's visual mode works in the prompt box.
- **What copies by keyboard** (documented):
  - `/copy` (last answer), `/copy <n>` (n-th last), `/copy btw`.
  - Full screen, transcript mode (Esc twice on an empty, idle prompt), key `c`: copies the focused **prompt** (yours), shows "Copied prompt" (changelog 1.5.29). `[` and `]` move between prompts. The key is not in the docs' table.
  - In the prompt box: Ctrl+C copies a mouse selection, Ctrl+X cuts (1.5.17).

## 4. Settings and screen modes

Every key found that touches this (D/cli/reference/, D/settings/):

| Key | What it does |
| :- | :- |
| `altScreenMode` | `"default"` (conversation inline; `/diff`, `/artifact`, `/help` full screen), `"always"`, `"never"` |
| `copyOnSelect` (default `true`) | Full screen: copy on release. Off: **only the artifact viewer** gives the mouse to the terminal (changelog 1.2.11) |
| `clearScrollbackOnResize` (default `true`) | Inline: clears the terminal's scrollback on a redraw after a resize |
| `editorMode`, `vimInsertFirst` | Vim editing of the prompt |
| `useTerminalCursor`, `historySize`, `verbosity`, `showThinking` | Not about the mouse |

- **Full screen with the mouse given back: no setting found** (docs, changelog, setting descriptions in the binary).
- The way past its capture is a modifier: "Full screen: flicker-free long chats (shift/option for native selection)" (binary); "Hold `Shift` while dragging for native terminal selection" (changelog 1.5.21, said of `/diff`). In StackADE that is StackADE's own highlight, fixed to the screen.

**What full screen gives that inline does not** (documented: D/settings/, changelog):

- No flicker in long chats, its own scrollbar, wheel scrolling, the prompt held at the bottom.
- A selection that stays on its words while dragging and scrolling, auto-scrolls past the edge and copies lines off screen (1.2.16).
- Cleaner copies: no border bars (1.5.28), table columns (1.5.13), prompts as typed (1.5.12).
- Click to expand (1.5.8), a pinned prompt and "↓ 25 lines" indicator (1.5.12), mouse in the prompt box and on questions (1.5.17, 1.6.4).
- Transcript mode with search (1.5.19). Inline has a rewind picker instead.

Inline keeps the whole session in the terminal's scrollback and "does not capture mouse inputs" (D/settings/).

## 5. Is the vanishing highlight known?

- **Not found.** Searched https://github.com/google-antigravity/antigravity-cli/issues (all states) for: `copyOnSelect`, "copy on select", "highlight selection", "selection disappears", "selection vanishes", "highlight disappears", "highlight cleared on mouse release", "copyOnSelect false", "ctrl+c selection", "ctrl+c copy selected text", "disable mouse capture", and "mouse" and "copy" in titles. No fix in the changelog up to 1.6.7.
- Close, none the same: #2022 (copy on select in the prompt box too; describes Ctrl+C copying there), #1821 and #2366 (double and triple click), #2543 (conhost), #670 (asked for an off switch; `copyOnSelect` came in 1.1.8), #121 (selection in full screen, open).
- The binary's description of the setting speaks of the artifact viewer and the prompt box, not of the conversation. Whether the vanishing is meant is not known.
- **Where to report:** that tracker (issues on, no discussions), or `/feedback` inside the CLI. Nothing was posted.

## 6. What could work, ranked

Ranked by how much of the wish it meets for the risk. Everything marked "try" is unproven.

### 1. Run it inline

- **Takes:** `altScreenMode: "default"`: per launch with `--settings`, or in `settings.json` for a typed `agy`. StackADE's highlight and Ctrl+C exist and were seen to work there.
- **Why it should follow the words:** lines that have gone into the scrollback keep their place in xterm's buffer, and a selection is tied to buffer lines (inferred).
- **Lost:** everything in the full-screen list above; `/diff` and the like still take the mouse.
- **Try:** a highlight while a long answer arrives, both on lines already scrolled away and in the part Antigravity is still redrawing; after a resize (scrollback is cleared); what the copied text looks like (padding, hard wraps).

### 2. Full screen: StackADE holds back the release

- **How:** leave `copyOnSelect` **on**. On a drag, StackADE sends press and motion but not the release. Antigravity keeps drawing its highlight. On Ctrl+C, StackADE sends the release (Antigravity copies, highlight goes) and **not** the Ctrl+C, so there is no exit risk.
- **Takes:** code in StackADE's mouse handling; holding back later hover and focus reports, which end a drag (changelog 1.5.32); `copyOnSelect` on for the session.
- **Known weak point:** the far end of a running drag follows the **pointer's cell**, not the words (live note: "growing down to the pointer"). While text arrives the highlight would grow. Two possible cures, both to try:
  - send motion reports that move the end with the words;
  - send one wheel-up tick after the drag, since a view scrolled up stays put while output arrives. This holds the screen, as Codex CLI does, and needs the end corrected by the 3 lines.
- **Lost:** the highlight goes on copying; Antigravity's colours (unreadable in the light theme, live note); the view may be held.
- **Try:** that a held drag survives minutes; what ends it without copying (Esc, a new press), because a hover or focus loss may count as a release and copy; what Esc does during a running turn (since 1.6.5 it releases the drag instead); a drag past the edge (auto-scroll); a highlight in the prompt box.

### 3. StackADE's own highlight, moved with the words

- **How:** as today's fallback, but on each repaint StackADE finds how far the rows moved and moves its selection.
- **Takes:** StackADE code that matches screen rows between frames.
- **Lost:** only what is on screen can be highlighted and copied; none of Antigravity's clean copying; matching can fail on repeated or re-wrapped lines.
- **Try:** streaming, expanding tool blocks, resize.
- A variant: read Antigravity's highlighted cells (palette 4) and copy them itself under option 2, leaving `copyOnSelect` off. Same loss of off-screen lines.

### 4. A second view of the text

- **How:** a StackADE pane built from the transcript file, or `agy --hub` or Remote Control in a browser view.
- **Takes:** a reader for the JSONL, or hosting the web UI.
- **Lost:** it is not the terminal highlight. `--hub` is a separate session host; Remote Control sends the session through Google.
- **Try:** how fast the transcript follows a streaming answer; whether `--hub` may open a conversation a tab has open.

### 5. Point people to `/copy`

- **Takes:** nothing. **Lost:** no selection: whole answers or your own prompts only. `/copy` needs the prompt box.

### Beside all of these

Report it upstream: keep the highlight on release when `copyOnSelect` is off and let Ctrl+C copy it, as the prompt box already does. Only Antigravity can give exactly what is wanted. No timing can be promised.

`agy acp` (a StackADE-drawn conversation in place of the TUI) would give full control and is too large a change for this problem.

## What this changes in earlier notes

- `2027-01-01-antigravity-highlight-ctrlc.md`, "no way to copy from the conversation": true of the mouse highlight; `/copy` and transcript mode's `c` copy whole messages.
- `2027-01-01-harness-highlight-colours.md`, section 3, "Inline rendering leaves the mouse to the terminal": now also in the vendor's docs (D/settings/).
