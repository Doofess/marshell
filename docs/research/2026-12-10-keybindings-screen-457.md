# A Keybindings screen in Settings (#457): research (2026-12-10)

From the owner's claude.ai Project, 2026-12-10; copied into the repo on 2026-12-10 with names removed.

Question (issue #457): how should Marshell build a Keybindings screen in Settings, a sub-screen "like in video games such as World of Warcraft", where every binding can be changed? It is the rebinding slice that `docs/PLAN.md` §7 already plans ("all bindings are rebindable … checked by a pure function against the other bindings and a reserved list, with the reason in a sentence"). The first known need comes from #421's rulings: Paste moves to Ctrl+V by default, Ctrl+Shift+V stops pasting unless Paste is bound to it, and the screen is where a person moves Paste back to Ctrl+Shift+V to give Ctrl+V to vim and bash.

Read only. No code was changed. Marks: **[V]** verified (read in source or primary docs, or run here), **[I]** inferred (reasoned from verified facts, or taken from a secondary source; says which).

Repo state read: `main` at `85c3a77d` (2026-12-08). #421's fix is not on `main` yet, so Paste is not a keymap command today [V: no `paste` id in `src/lib/keymap.ts`; no branch for it in the branch list].

Related: `2026-12-10-wispr-flow-dictation-421.md` (why Ctrl+V reaches the program as ^V), `docs/research/2026-12-04-altgr-detection.md` (what a keydown handler can tell about AltGr).

---

## Answer in short

1. **Layout.** Every good screen is the same shape: a searchable list of every command, grouped in categories, one row per command with its key slots, and per-row reset. Games (WoW, Elder Scrolls Online) show two key slots per action; editors (VS Code, JetBrains, Windows Terminal) allow any number. VS Code and Blender also search *by key*: press a chord and the list filters to what uses it. [V for VS Code, Windows Terminal, Blender, ESO; I for WoW's two columns, see §2]
2. **Capture.** All of them capture by focusing a field and listening for one key-down that isn't a lone modifier. Esc cancels (VS Code) or is captured (Windows Terminal); plain Tab and Shift+Tab are never captured, so the keyboard can still leave the field (Windows Terminal); keys the capture can't take come from a pick list (JetBrains). [V]
3. **Conflicts.** Three policies exist: steal silently and report after (WoW, from a player's report), warn inline and unbind the other on confirm (ESO, Windows Terminal), or allow duplicates and show a count (VS Code). Marshell's rule is one chord, one command, so it should warn inline in a sentence before the change, offer "use it and leave the other unbound" and "swap", and refuse reserved chords with their reason. [V for the three tools' code; recommendation I]
4. **The terminal's cost.** In xterm.js 6.0.0 a Ctrl+Shift+letter sends *nothing* to the program, so the app family costs the program nothing; a plain Ctrl+letter sends a control code, and every letter has a job in bash, vim, PowerShell or a harness. So the screen should split chords into three tiers: free (Ctrl+Shift+key, Cmd+key), costly but allowed with a sentence naming the loss (other Ctrl, Alt or F-key chords), and never (Ctrl+C, Ctrl+D, Ctrl+Z, the Enter/Tab/Backspace/Esc aliases, Shift+Tab, bare keys). [V for xterm and the tables; tiers I]
5. **Layouts.** Matching by `KeyboardEvent.code` is right, but today's *labels* are US names: `keyText("KeyQ")` prints "Q" for a key that a French AZERTY keyboard labels A. WebView2 has `navigator.keyboard.getLayoutMap()`, which gives the character of each physical key for the person's layout; WKWebView and WebKitGTK don't, so a fallback learns labels from key-downs, as VS Code does. Capture refuses a chord that reads AltGr. [V]
6. **Accessibility.** The capture field should be a focused read-only text field so screen readers go to focus mode, every verdict goes through the one `Announcer`, Esc and Tab leave capture, and forced colours need text and icons, never colour alone. [V for Marshell's rules and the tools' patterns; screen-reader behaviour inside capture I, needs a hand check]
7. **Storage.** Put custom bindings in their own versioned file, `~/.marshell/keybindings.json`, holding only the person's overrides. In `settings.json` an older Marshell would drop them on its next save, or (with a version bump) refuse to save any setting. A new default that lands on a key the person took loses: the person's binding wins and the screen says so once. [V for the store's rules; design I]

The smallest first slice is one key per command, rebind and reset by capture, conflicts with "use it and unbind the other", the three tiers, layout labels everywhere keys are shown, and the new file. Section 9 lists it as tickets; section 10 lists 16 questions with a recommended answer for each.

---

## 1. What Marshell has today

| Fact | Where | Mark |
|---|---|---|
| One keymap, `COMMANDS`, 100+ commands, each with an `id`, `label`, `group` ("Terminals", "In the terminal", "Window", "App") and at most one `binding`. Most have no key and run from the palette. | `src/lib/keymap.ts:57-169` | V |
| A binding is not a free chord but a *family*: the app modifier (Ctrl+Shift, or Cmd on macOS) by default, or `plain`, `nav`, `shift`, `ctrl`, `cmdShift`, with an optional `alt` and a whole-binding `mac` override. | `src/lib/keymap.ts:6-20`, `src/lib/bindings.ts:16-25` (`chordOf`) | V |
| Matching is by `code` with exact modifiers; `findCommand` returns the first command whose chord equals the event's. | `src/lib/bindings.ts:27-37` | V |
| The pure checks exist already: `bindingConflicts`, `reservedReason` (returns the reason sentence) and `problemsIn` (every duplicate and reserved binding in a keymap). `RESERVED` holds 30-odd chords with their reasons, per OS. | `src/lib/bindings.ts:39-98` | V |
| `RESERVED` still says "Ctrl+Shift+V is how a terminal pastes" (all OSes). After #421 that stops being true by default, but Paste must still be bindable there. So the reserved list needs an exception per command, or that entry goes. | `src/lib/bindings.ts:65` | V (the entry); I (the needed change) |
| A key label is the code with `Key`/`Digit` cut off, so "KeyQ" prints "Q" whatever the layout. | `src/lib/keymap.ts:28-33` | V |
| The terminal gives a key to the app when `sessionShortcut` matches it, unless AltGr is held (`getModifierState("AltGraph")`), in which case the terminal types it. | `src/features/terminal/terminalKeys.ts:12-25`, `TerminalView.tsx:244-262` | V |
| The cheat sheet reads `COMMANDS` and lists only bound commands, plus `onSheet` ones as "Not bound". | `src/features/shortcuts/ShortcutSheet.tsx:18-33` | V |
| The navigation modifier is planned as a setting (PLAN §7) but the app always uses the default. | `src/features/sessions/useNavigation.ts:147` (`DEFAULT_NAV_MODIFIER`) | V |
| Settings has 15 sections; "Terminal" is the second. Esc closes Settings unless the key-down was already `preventDefault`ed. | `src/features/settings/settingsSections.ts:4-20`, `SettingsShell.tsx:9-11` | V |
| `settings.json` is versioned (`VERSION = 1`), written atomically with a `.bak`; a newer-version file reads as defaults, and `store::write` refuses to write over a newer version. Unknown fields are not kept: `FileDoc` has no catch-all. | `crates/core/src/settings.rs:13-63, 186-188, 243`; `crates/core/src/store.rs:33-61` | V |
| Commands that wait for rebinding: the three Mark commands, the panel and pane commands, the five session modes, Pause/Continue. | `keymap.ts:63-65, 77-85`; PLAN line 1944, 2666 | V |

---

## 2. How games and tools design the screen (question 1)

| | Layout and categories | Search | Capture | Esc and Tab while capturing | Keys per action | Reset | Import / export |
|---|---|---|---|---|---|---|---|
| **World of Warcraft** | A section of Options since 10.0 (redesigned 6.0); bindings for one character or for all characters on the realm. [V, warcraft.wiki.gg "Key Bindings"] | — | Click a slot, press a key. [I, common use; the wiki doesn't describe it] | Not documented. | Any number in the API; "the Key Bindings UI shows only the first two" (Key 1, Key 2). [V, wiki "API SetBinding"] | Reset per key by setting the default again; "LoadBindings(DEFAULT_BINDINGS)" is all or nothing. [V, same page] | No (add-ons do it). [I] |
| **Elder Scrolls Online** (UI source published) | Layers and categories, one row per action with one button per binding slot. [V, `keybindings.lua`] | — | A bind dialog listens for key-down and key-up and builds the chord while keys are held; a key can't be its own modifier. [V] | The dialog has Bind, Unbind, Default and Cancel buttons. [V] | Several slots per row (`control.bindingButtons`). [V; count not stated] | "Default" puts the default key in the dialog without saving it. [V] | No. |
| **VS Code** | Keyboard Shortcuts editor: a table of Command, Keybinding, When, Source; context menu Change Keybinding…, Add Keybinding…, Remove Keybinding, Reset Keybinding, Show Same Keybindings. [V, `keybindingsEditor.ts:487-834` at `e68f860`] | By name, and "Record Keys": press a chord to filter by it; "@source:user" shows only changes. [V, same file 144, 369, 450; docs] | A widget: "Press desired key combination and then press ENTER." [V, `keybindingWidgets.ts:169`] | Enter accepts and Esc cancels, so neither can be recorded there. [V, `keybindingWidgets.ts:92-104`] | Any number (one rule per key). [V, docs] | Per row. [V] | The file is the format (`keybindings.json`, removal rules with "-command"). [V, docs] |
| **JetBrains IDEs** | Keymap page: a tree of actions by category; predefined keymaps are read-only and an edit makes a derived copy. [V, docs "settings-keymap"] | By action name, and "Find Action by Shortcut". [V] | A dialog shows the chord pressed; "Second stroke" for two-step chords. [V, 2018.3 docs] | Enter and Esc act on the dialog; a special-keys menu picks them instead. [V, docs] | Any number. [V] | "Restore Defaults" on a derived keymap. [V] | Keymaps as files. [I] |
| **Windows Terminal** | Actions page; the key editor is a `KeyChordListener` text box. [V, `TerminalSettingsEditor` at `5f3c142`] | — | Key-down in the text box; lone modifiers are ignored; the chord's text is announced through a UI Automation notification. [V, `KeyChordListener.cpp:105-145`] | Plain Tab and Shift+Tab are let through "for keyboard navigation", so they can't be recorded; Esc is recorded like any key. [V, line 136-140] | Any number (`keys` takes an array); `"id": null` or `"unbound"` gives a default key back to the program. [V, Learn "actions"] | — | `settings.json`. [V] |
| **Blender** | Preferences, Keymap: a tree per editor, presets. [V, `rna_keymap_ui.py` at `8c968e2`] | Filter by Name, or "Search by Key-Binding". [V, line 586-594] | Click the key button, press a key. [I, not read in the C source] | Not read. | Any number. [I] | "Restore" per keymap. [V, line 79, 523] | "Import..." and "Export..." of key configurations. [V, line 562-563] |
| **Claude Code** (a harness, for its own TUI) | `~/.claude/keybindings.json`, blocks per context, `null` unbinds. [V, docs "keybindings"] | — | No capture UI; the file only. [V] | — | Several keys per action. [V] | Delete the line. [V] | The file. [V] |
| **Antigravity CLI** | `~/.gemini/antigravity-cli/keybindings.json`, many keys per action, `[]` disables; `cli.exit`, `cli.escape` and `cli.enter` can't be disabled; a broken entry falls back to its default alone. [V, docs "CLI settings and tips"] | — | — | — | Many. | Delete the file. [V] | The file. |

What the best of them share [I]: every command is listed, bound or not; a search by name and by key; a visible "changed" mark per row with reset beside it; the key field doubles as the capture field; plain Tab is never captured; and the file under the screen is plain and documented.

---

## 3. Conflicts and reserved keys (question 2)

| Product | When the key is taken | Exact wording | Mark |
|---|---|---|---|
| World of Warcraft | Binds it and unbinds the other, then says so in chat. | "Action CLICK BT4Button90:LeftButton is Now Unbound!" (quoted in a player's forum post) | I (secondary source) |
| Elder Scrolls Online | Before Bind is pressed, two inline lines name the action that has the key and the action that would lose it; Bind is disabled for an action that isn't rebindable, or when the save limit would be passed. | String ids `SI_KEYBINDINGS_ALREADY_BOUND`, `SI_KEYBINDINGS_WOULD_UNBIND`, `SI_KEYBINDINGS_CANNOT_BIND_TO` (texts not in the file) | V (source) |
| Windows Terminal | A flyout before saving. | "The provided key binding is already being used by the following shortcut:" then the name in quotes, then "Would you like to overwrite it?" and a Yes button. | V (`Resources.resw:1913-1922`, `ActionsViewModel.cpp:1510-1534`) |
| VS Code | Allows both; the widget counts them, announces it, and the count is a link to the list. | "1 existing command has this keybinding" / "{0} existing commands have this keybinding", sent through `aria.alert`. | V (`keybindingWidgets.ts:227-238`) |
| JetBrains | A warning in the shortcut dialog; for system shortcuts on macOS, a list of clashes. | Docs: the dialog shows "a warning if it conflicts with existing shortcuts". Button wording not verified. | V (docs) / I (buttons) |
| Claude Code | Reserved chords can't be rebound, each with a reason in a table; duplicates and reserved clashes go to the debug log. | "Ctrl+C: Hardcoded interrupt/cancel", "Ctrl+M: Claude Code always receives it as Enter" | V (docs) |

**For Marshell** [I]: the keymap is one chord, one command (`findCommand` takes the first match, so a duplicate would silently shadow), so VS Code's "allow both" doesn't fit. ESO and Windows Terminal's pattern fits: say it in a sentence before anything changes, and let the person choose. Suggested wording, in Marshell's copy style (sentence case, the undo path named):

- **Taken by another command:** "Ctrl+Shift+U is the key for Mark unread." Buttons: "Use it for Paste" (Mark unread is left with no key), "Swap keys" (Mark unread gets Paste's old key; shown only when that key passes the check for Mark unread), "Cancel".
- **Reserved:** "Ctrl+Shift+Z can't be used: it is Redo in a text box." (The reasons already in `RESERVED`, after "can't be used:".)
- **Costly:** "Ctrl+V will paste. The program in the tab will no longer get Ctrl+V: vim uses it for block selection, and bash to type the next key as it is." Buttons: "Use Ctrl+V", "Cancel".
- **Never:** "Ctrl+C can't be used: it stops the running program in every terminal."
- **After a reset all:** "All keys are back to their defaults." with Undo.

---

## 4. Terminal keys and app keys (question 3)

### What the program loses: xterm.js 6.0.0 decides [V]

`src/common/input/Keyboard.ts` at tag `6.0.0` (`f447274`):

- **Ctrl+letter** (Ctrl alone) sends the control code, `keyCode - 64` (line 308-310): Ctrl+V is 0x16.
- **Ctrl+Shift+letter** matches no branch that sends anything: the Ctrl branch requires `!ev.shiftKey` (line 308) and the fallback handles only `key === "_"` and `"@"` (line 361-367). So an app binding on Ctrl+Shift+letter costs the program nothing. Two exceptions by *character*: a Ctrl+Shift chord whose key types `_` sends ^_ (readline and Claude Code undo), and one whose key types `@` sends NUL. On a US layout that is Ctrl+Shift+Minus and Ctrl+Shift+2. The ban on punctuation removes the first; **Ctrl+Shift+2 (planned for "project 2" from slice 6aa-3) costs the program NUL on US-type layouts** [V from the code; the US key behaviour I].
- **Ctrl+digit** 3 to 7 send ESC, FS, GS, RS, US; 8 sends DEL (line 313-317).
- **Alt+letter** sends ESC then the letter; **Ctrl+Alt+letter** sends ESC then the control code (line 324-337). So Ctrl+Shift+Alt+T costs the program ESC ^T.
- Arrows, PageUp/Down, Home/End and F-keys with modifiers send CSI sequences with a modifier number (for example lines 300-304 for F12). Ctrl+Shift+PageUp is already Marshell's "previous prompt".
- The match uses `keyCode` (the Windows virtual key), not `code`. So on AZERTY the control code a key sends follows the letter printed on it, while Marshell's app match follows the position [V, line 308; I for its effect].

The cost of a chord can therefore be computed by a pure function that mirrors these branches, tested against a table, instead of hand-kept text [I].

### What each Ctrl+letter means to the programs people run in Marshell

| Key | bash/readline (emacs mode) [V, `bind -p`, bash 5.2.21, empty inputrc] | vim Normal / Insert [V, vimhelp index.txt] | PowerShell PSReadLine, Windows mode [V, Learn] | Harnesses [V docs unless marked] |
|---|---|---|---|---|
| A | start of line | add to number / insert last text | select all | screen's prefix (Claude Code docs) |
| B | back a char | page back / — | — | Claude Code: background the task; tmux prefix |
| C | (SIGINT from the tty) | interrupt / leave Insert | copy or cancel line | all three: interrupt or exit |
| D | delete char / EOF | half page down / unindent | — | Claude Code and Antigravity: exit; Codex: exit [I, secondary] |
| E | end of line | scroll / copy char below | — | Claude Code transcript: show all |
| F | forward a char | page forward / — | — | — |
| G | abort | file info / sub-commands | — | Claude Code: external editor; Antigravity: editor; Codex: editor [I, secondary] |
| H | Backspace | left / Backspace | Backspace | the same byte as Backspace everywhere |
| I | complete (Tab) | Tab | Tab | the same byte as Tab |
| J | accept line | down / Enter | — | all three: newline in the prompt |
| K | kill to end | — / digraph | — | Antigravity: approve the subagent action |
| L | clear screen | redraw | clear screen | Claude Code: redraw; Antigravity: clear |
| M | Enter | Enter | Enter | the same byte as Enter |
| N | next history | down / complete next | — | Claude Code lists: next |
| O | run and fetch next | older jump / one Normal command | — | Claude Code: transcript; Antigravity: expand tool output |
| P | previous history | up / complete previous | — | Claude Code lists: previous |
| Q | quoted insert (and XON) | flow control / as Ctrl+V | — | — |
| R | reverse search | redo / insert register | reverse search | Claude Code: history search; Antigravity: Artifact Review |
| S | forward search (and XOFF) | flow control | forward search | Claude Code: stash prompt |
| T | transpose chars | older tag / indent | — | Claude Code: to-do list |
| U | kill to start | half page up / delete line | — | — |
| V | quoted insert | **block selection** / insert next key as it is | paste | Claude Code: image paste on WSL (Alt+V on Windows); Codex: image then text paste; Antigravity: paste |
| W | kill word back | window prefix / delete word | delete word | — |
| X | prefix | subtract from number / completion prefix | cut | Claude Code: chord prefix (Ctrl+X Ctrl+K, …) |
| Y | yank | scroll / copy char above | redo | Antigravity: paste from kill ring |
| Z | (SIGTSTP from the tty) | suspend | undo | Antigravity: background the session; Claude Code's docs list it as the Unix suspend |

Also taken by the harnesses: **Shift+Tab** cycles the mode in Claude Code and Antigravity [V]; **Esc** interrupts or cancels in all three [V; Codex I]; **Alt+P/O/T** (Claude Code model, fast mode, thinking), **Alt+V** (Claude Code image paste on Windows), **Alt+M** and **Alt+J** (Antigravity) [V]; **F2, F4, F5** in Antigravity (rename and delete in the conversation picker, voice) [V].

**Side finding [V from code and docs, effect I]:** Marshell binds plain **F2** to Rename for every key-down in a terminal (`keymap.ts:69`, `shortcutOwner` in `terminalKeys.ts`), so in an Antigravity tab F2 never reaches agy's conversation picker. The screen would show that cost, and the owner may want to decide whether Rename keeps F2 by default.

### Tiers for the screen [I]

1. **Free:** the app family (Ctrl+Shift+key on Windows and Linux, Cmd+key on macOS), letters, digits and F-keys, minus `RESERVED`. No cost line, except Ctrl+Shift+2's NUL.
2. **Costly, allowed after a sentence:** plain Ctrl+letter (with the table's line for that letter), Alt+letter, Ctrl+Alt+letter, plain F-keys (F2's Antigravity line), Ctrl or Alt with an arrow or Page key. The sentence names the programs from the table; it is shown before the change and stays visible on the row as a small "the tab loses Ctrl+V" note.
3. **Never:**
   - Ctrl+C, Ctrl+D, Ctrl+Z: interrupt, end of input, suspend in every shell and all three harnesses.
   - Ctrl+H, Ctrl+I, Ctrl+J, Ctrl+M (and Ctrl+[, already punctuation): the same bytes as Backspace, Tab, newline and Enter.
   - Shift+Tab: mode switching in two of the three supported harnesses, and Tab order in every dialog.
   - Every bare key the reserved list already names (Tab, Esc, Enter, Backspace, Space, arrows), and bare letters, digits and punctuation (they type).
   - Any chord that reads AltGr (it types a character on that layout).
   - The system's own (`RESERVED` already: Ctrl+Shift+Esc, ⌘Tab, ⌘Space, …), and the navigation chords while the navigation modifier is that family.

Paste on Ctrl+V (#421's default) is tier 2 by this scheme: the default itself shows the cost line, which is the honest place to tell a vim user where to give Ctrl+V back.

**Prior art for exactly #421's choice [V]:** Windows Terminal binds Paste to Ctrl+V, Ctrl+Shift+V and Shift+Insert by default, and its docs show `{ "id": null, "keys": ["ctrl+v"] }` for giving Ctrl+V back to vim's block selection. Its Copy on Ctrl+C sends the key to the program when nothing is selected.

---

## 5. Physical keys across layouts (question 4)

- **Matching by `code` stays right** [V, PLAN §7; VS Code dispatches on `code` on macOS and Linux "using produced characters" to map, and on `keyCode` on Windows: wiki "Keybinding Issues"].
- **Labels are wrong today for Latin layouts that move letters** [V from `keyText`; effect I]. On AZERTY the physical key `KeyQ` prints A, so the cheat sheet's "Side pane Ctrl+Shift+Q" sends a French user to the key printed Q, which is `KeyA`, Browser panel. The same holds for Dvorak and German Z/Y. This is a bug in what exists, independent of the new screen.
- **`navigator.keyboard.getLayoutMap()`** returns a map from `code` to the character the key types with no modifiers, for writing-system keys only; dead keys come back as the standalone accent; a `layoutchange` event fires when the layout changes, on return to the foreground if it changed in the background. It is limited to secure contexts and the top-level document. It uses "the highest-priority ASCII-capable layout", so on a PC with Hebrew and US installed, labels stay Latin even while Hebrew is active. [V, WICG spec; MDN]
  - Support: Chromium 69+, Edge 79+, so WebView2 has it; not Firefox; not Safari, and WebKit's bug 186680 is still open, so not WKWebView or WebKitGTK. [V, caniuse; WebKit bugzilla]
  - Marshell's webview is a secure context in practice: the app already calls `navigator.clipboard.writeText`, which needs one (`LiveHistory.tsx:354` and others) [I].
  - VS Code's web build uses it the same way, listens for `layoutchange`, and catches the throw from a nested frame; when the API is missing it learns `code → key` from unmodified key-downs [V, `keyboardLayoutService.ts:89-98, 400-440` at `e68f860`]. Marshell can do the same for macOS and Linux.
- **What a label should show** [I]: the layout's character ("Ctrl+Shift+A" on AZERTY for `KeyQ`), with the US name in the accessible description and a tooltip when they differ ("the key that is Q on a US keyboard"), so a person reading a guide written for US keyboards can still find it. On a non-ASCII-only layout (Russian alone), the map gives Cyrillic; show it, with the US name beside it.
- **AltGr in capture** [V for the rule from the 2026-12-04 study]: refuse a captured chord when `getModifierState("AltGraph")` is true, with "That key types a character on your keyboard layout." Never infer AltGr from Ctrl and Alt together; Reopen is Ctrl+Shift+Alt+T.
- **Dead keys** [V for xterm line 337-345 and the spec; handling I]: a key-down can carry `key === "Dead"`; the `code` is still the position, so capture keeps the code and ignores `key`. Ignore key-downs with `isComposing` true (an IME is composing).
- **Paste on Dvorak, an open risk** [I]: Wispr Flow sends Ctrl+V with `SendInput` (#421 report). On Dvorak the key that types V is not `KeyV`, so if Windows reports the scan code of the Dvorak V, a by-position Paste on `KeyV` misses the dictation tool's Ctrl+V, the bug #421 fixes. Windows apps match Ctrl+V by virtual key, which follows the letter. Not tested; it is question 10.

---

## 6. Accessibility (question 5)

Marshell's rules [V, `.claude/rules/ui.md`]: everything works by keyboard alone and in forced colours; `Announcer` is the only live region; forced-colour rules use system colours only.

How the tools do it [V]: Windows Terminal records into a text box and raises a UI Automation notification with the chord's text each time it changes; VS Code gives each row an accessible name of command, key, context and source, plus "use space or enter to change the keybinding", and announces the conflict count with `aria.alert`.

Screen readers [V for the cited facts, I for Marshell's behaviour]: in browse mode they keep keys for themselves; a text field puts JAWS in focus mode automatically and NVDA on Tab into it; `role="application"` is a different mode and makes Tab unusable, so avoid it. NVDA's pass-through (NVDA+F2) sends the next key to the app; NVDA's own modifier is Insert by default. Avoid chords that start screen readers or their commands (a commenter's example: Google Docs taking Ctrl+Alt+N, NVDA's default start key).

Recommended [I]:
- **Row:** the command's name, a key button per slot ("Paste, key: Ctrl+V. Press Enter to change."), a Reset button shown only when the key differs from the default, and a "Changed" text mark (never colour alone).
- **Capture:** Enter or Space on the key button turns it into a read-only text field with focus. Announce "Press the new keys for Paste. Esc cancels." Lone modifiers are ignored, and the held modifiers may show as "Ctrl+Shift+…".
  - The capture listener runs at the window in the capture phase, so no app shortcut runs while capturing, and it `preventDefault`s Esc, so Settings doesn't close.
  - Plain Tab and Shift+Tab leave the field and cancel, as in Windows Terminal.
- **Verdict:** shown under the row as one sentence with its buttons (section 3), announced once through `Announcer`, with the keyboard on the first button. Enter on that button commits.
- **Keys capture can't take:** Esc, Tab and Enter are all tier 3 anyway, so the first slice needs no pick list. A "Choose keys…" form (modifier checkboxes and a key list, as JetBrains has) helps a person whose screen reader eats a chord; it can come later, since pass-through covers it meanwhile.
- **Forced colours:** key caps as `<kbd>` with a `ButtonText` border, capture state with a `Highlight` outline, cost and conflict lines with an icon and text.
- **Hand checks for sign-off:** NVDA and Narrator in WebView2, capture of Ctrl+Shift+U and Ctrl+V with each running; does NVDA pass Ctrl+Shift+letter in focus mode; does Esc in focus mode reach the page or switch NVDA back to browse mode (not found in the guide's first 100 000 characters).

---

## 7. Storage (question 6)

Facts [V]: `~/.marshell/settings.json` holds how the app looks; `store::write` keeps a `.bak`, writes atomically and refuses to write over a newer version; a newer version reads as defaults; `FileDoc` keeps no unknown fields.

So [I]:
- **Inside `settings.json` without a version bump:** an older Marshell (after a downgrade, or a second install) reads the file, drops `keybindings`, and the next time anything in Settings is saved, the custom keys are gone.
- **Inside it with a bump:** the older build refuses to save any setting at all.
- **Its own file, `~/.marshell/keybindings.json`** (new `paths::keybindings_file`), versioned through `store` like the others: an older build never opens it. This is also the shape VS Code, Claude Code and Antigravity use (a keybindings file beside the settings).

Format [I], overrides only, keyed by command id, each value the full list of keys for that command, or `[]` for "no key":

```json
{
  "version": 1,
  "keys": {
    "paste": ["ctrl+shift+KeyV"],
    "mark-unread": ["ctrl+shift+KeyU"],
    "rename": []
  }
}
```

- A key is written with modifiers then the `code`, lowercase modifiers in a fixed order (`ctrl+shift+alt+meta+`), so a hand-edited file and an export read the same on any layout. The file is per machine, so it holds literal chords; the default families (`app`, `nav`, `mac` overrides) stay in code.
- A command absent from `keys` follows the build's default, so a new version may change it.
- **A new default on a key the person took:** resolve in one pure function. The person's binding wins; the new default is dropped for them; the screen shows it once, at the top: "New in this version: Focus mode would be Ctrl+Shift+I, which you use for Mark unread. It has no key for now." The same function reports a hand-edited file's duplicates and reserved chords, which load as "no key" rather than shadowing.
- Lenient reading per entry, as `lenient_browser` does: an unknown command id or a bad key string is skipped and logged by name, and the rest loads.
- **Import and export:** the file is the export. A later slice can add "Export…" and "Import…", where an import runs every key through the same check and lists what it skipped, with reasons.

---

## 8. Recommended design for Marshell [I]

- **Where:** a Settings section "Keybindings" after "Terminal", also reached from the cheat sheet ("Change keys…") and the palette ("Settings: Keybindings…"). WoW has its Key Bindings in Options; one place is enough.
- **Top of the screen:** a search box (by command name), a "Search by keys" toggle that captures a chord and filters to it (VS Code's Record Keys, Blender's Search by Key-Binding), a "Changed only" filter, and "Reset all keys" with Undo.
- **Body:** the cheat sheet's groups (Navigation, Terminals, In the terminal, Window, App), every command the window runs, bound or not, one row each: name, Key 1, Key 2 (second slice), Reset, and the cost note when tier 2.
- **Capture and verdict:** as in section 6. One pure function, `checkBinding(commandId, chord, keymap, os, nav)`, returns `ok`, `costly(sentence)`, `taken(otherId, canSwap)`, or `refused(sentence)`. It extends today's `reservedReason` and `bindingConflicts` and holds the tier rules, the per-command allowances (Paste may take Ctrl+Shift+V, Copy Ctrl+Shift+C) and the cost table.
- **Applying:** at once, as the other Settings sections do, with per-row Reset and an Undo for Reset all. A game's OK/Cancel would be a second state to keep in sync with the running keymap.
- **The keymap becomes data:** `COMMANDS` keeps the defaults; `effectiveKeymap(defaults, overrides, os, nav)` resolves them; `findCommand`, the cheat sheet, the palette, the menus and `shortcutOwner` read the result. Today the `Binding` type is a family; the overrides need a plain chord type (`Chord` in `bindings.ts` already is one).
- **Labels everywhere:** one `keyLabel(code)` that reads the layout map in WebView2, learns from key-downs elsewhere, and falls back to today's `keyText`.
- **What is not rebindable:** the keys inside a widget (approve-card Y/N/A/T, the file tree's arrows, the tab strip's Delete). They are a widget's own keys, not commands. PLAN keeps them as they are.

---

## 9. The smallest first slice [I]

Goal: Paste can move to Ctrl+Shift+V, and any command can get, change or lose its key, with the reason for every refusal.

Tickets per the roster (one area and one language each):

1. **Core (Rust): keybindings file.** `paths::keybindings_file`; a `Versioned` doc read leniently per entry; `GET` and `PUT /v1/keybindings` (whole document, shape checked only); protocol types that only add. The core doesn't judge chords; the pure TypeScript check does (PLAN §7). Tests: missing, broken, newer-version and partly bad files.
2. **Shell (TypeScript): the resolved keymap and its check.** Blocked by 1 and by #421's fix (which adds the Paste command).
   - `effectiveKeymap`, `checkBinding` with the three tiers, the cost sentences from section 4's table, and `RESERVED`'s Ctrl+Shift+V entry replaced by a Paste-only allowance.
   - Every reader switched to the resolved keymap: `findCommand`, the cheat sheet, the palette, the menus, `shortcutOwner`.
   - `keyLabel` from `getLayoutMap`, with the fallback; this also fixes the AZERTY labels in the cheat sheet.
   - Table tests for the tiers, for a new default on a taken key, and for the labels.
3. **Shell (TypeScript): the Keybindings section.** Blocked by 2.
   - One key per command, search by name, capture, the verdict with "use it and unbind the other", per-row and all reset, and the announcements.
   - Needs a live check: capture of Ctrl+V and Ctrl+Shift+V, Paste moved and working in a pwsh tab and a vim-in-WSL tab, AZERTY labels, NVDA during capture.

Later slices: Key 2 per command; Swap; search by keys; "Choose keys…"; the navigation-modifier choice moved here; export and import; binding the Mark, panel and mode commands that wait for this (they work in slice 1 already, since every command is listed).

---

## 10. Questions for the owner, each with a recommended answer

1. **Where does the screen live?** Recommended: a Settings section "Keybindings" after Terminal, with a "Change keys…" link on the cheat sheet and a palette command.
2. **How many keys per command?** Recommended: two (Key 1, Key 2), as in WoW, and only one in the first slice. Paste is the first command that wants two (Ctrl+V and Shift+Insert, the key some dictation tools send).
3. **When the key is taken?** Recommended: a sentence before anything changes, then "Use it for <command>" (the other is left with no key) or "Cancel"; "Swap keys" in the second slice. Never steal silently as WoW does.
4. **Which chords may be bound?** Recommended: the three tiers of section 4. The app family is free. Other Ctrl, Alt and F-key chords are allowed after a sentence naming what the tab loses. Ctrl+C, Ctrl+D, Ctrl+Z, Ctrl+H/I/J/M, Shift+Tab, bare keys and AltGr chords are never allowed.
5. **Does the ban on punctuation stay?** Recommended: yes. The layout map could label punctuation, but its position and AltGr need still vary by layout, which is why PLAN banned it.
6. **Where are custom keys stored?** Recommended: a separate `~/.marshell/keybindings.json` holding overrides only, not `settings.json`, so a downgrade neither drops them nor blocks every other setting.
7. **A new default lands on a key the person took?** Recommended: the person's key wins, the new command has no key for them, and the screen says so once at the top.
8. **How are keys labelled?** Recommended: the character the person's layout prints on that key (`getLayoutMap` in WebView2, learned from key-downs elsewhere), with the US name in the description when different. Fix the cheat sheet's AZERTY labels in the same slice.
9. **Do changes apply at once?** Recommended: yes, with per-row Reset and Undo for Reset all, like the rest of Settings.
10. **Does Paste match Ctrl+V by the letter as well as the position?** Recommended: yes, for Paste (and Copy, if it gets a key) only, so a dictation tool's synthetic Ctrl+V works on Dvorak and similar layouts. That is a stated exception to PLAN's by-position rule. Check it on a Dvorak layout in the live check; if `SendInput` turns out to report `KeyV` there, drop the exception.
11. **Should F2 stay Rename by default?** Recommended: yes, with the cost shown on its row ("Antigravity's conversation picker loses F2"). Rename is a list action that many tools put on F2, and the person can now move it.
12. **What about Ctrl+Shift+2 for "project 2" in slice 6aa-3?** Recommended: keep it, and show its cost (NUL, emacs's set-mark, on US-type layouts) on the row. Few programs in a tab use it.
13. **Per-project keys, like WoW's per-character ones?** Recommended: no. One keymap per machine.
14. **Two-step chords (Ctrl+K then Ctrl+S)?** Recommended: no. They need a wait state that would hold keys back from the program in the tab.
15. **Import and export?** Recommended: later. The file is plain JSON and is the export meanwhile; the screen gets an "Open the file" link.
16. **Should widget keys (approve card Y/N/A/T, file tree, tab strip) and the navigation modifier be on this screen?** Recommended: widget keys no; the navigation-modifier choice yes, in a later slice, at the top of this screen, since PLAN plans it as a setting.

---

## Not settled

- WoW's exact conflict behaviour and its two-column layout come from a player's post and the wiki's API page, not from the game's UI source (the source mirror is outside this session's access).
- Blender's capture (Esc handling) and JetBrains' conflict button wording were not read in source.
- Codex CLI's default keys come from a secondary article (`codex.danielvaughan.com`), except Ctrl+V/Shift+Insert, read in `codex-rs` for #421.
- Live-check items: `getLayoutMap()` in Marshell's WebView2 (expect a map); AZERTY labels; Wispr Flow's Ctrl+V `code` on Dvorak; NVDA and Narrator during capture; Ctrl+Shift+2's NUL in a real bash tab.

## Sources

Repo (`main` at `85c3a77d`): `src/lib/keymap.ts`, `src/lib/bindings.ts`, `src/lib/appShortcuts.ts`, `src/lib/navigation/modifier.ts`, `src/features/shortcuts/ShortcutSheet.tsx`, `src/features/terminal/terminalKeys.ts`, `src/features/terminal/TerminalView.tsx`, `src/features/settings/settingsSections.ts`, `src/features/settings/SettingsShell.tsx`, `src/features/settings/LiveSettings.tsx`, `crates/core/src/settings.rs`, `crates/core/src/store.rs`, `crates/core/src/paths.rs`, `docs/PLAN.md` §7 (lines 667-756), `docs/research/2026-12-04-altgr-detection.md`, `.claude/rules/ui.md`; issues #457 and #421 (body and comments).

Source code read (shallow clones):
- microsoft/vscode `e68f860`: `src/vs/workbench/contrib/preferences/browser/keybindingWidgets.ts`, `keybindingsEditor.ts`; `src/vs/workbench/services/keybinding/browser/keyboardLayoutService.ts`
- microsoft/terminal `5f3c142`: `src/cascadia/TerminalSettingsEditor/KeyChordListener.cpp`, `ActionsViewModel.cpp`, `Resources/en-US/Resources.resw`
- blender/blender `8c968e2`: `scripts/modules/rna_keymap_ui.py`
- xtermjs/xterm.js `6.0.0` (`f447274`): `src/common/input/Keyboard.ts`
- Elder Scrolls Online UI source: https://esodata.uesp.net/101040/src/ingame/keybindings/keyboard/keybindings.lua.html

Docs:
- VS Code: https://code.visualstudio.com/docs/configure/keybindings, https://code.visualstudio.com/docs/terminal/advanced, https://github.com/Microsoft/vscode/wiki/Keybinding-Issues
- Windows Terminal: https://learn.microsoft.com/en-us/windows/terminal/customize-settings/actions
- JetBrains: https://www.jetbrains.com/help/idea/settings-keymap.html, https://www.jetbrains.com/help/idea/2018.3/configuring-keyboard-and-mouse-shortcuts.html
- World of Warcraft: https://warcraft.wiki.gg/wiki/Key_Bindings, https://warcraft.wiki.gg/wiki/API:SetBinding, https://us.forums.blizzard.com/en/wow/t/what-key-did-i-unbind/1864360
- Claude Code: https://code.claude.com/docs/en/keybindings
- Antigravity CLI: https://antigravity.google/docs/cli/using.md
- Codex CLI (secondary): https://codex.danielvaughan.com/2026/05/06/codex-cli-configurable-tui-keymaps-custom-keyboard-shortcuts/
- PSReadLine: https://learn.microsoft.com/en-us/powershell/module/psreadline/about/about_psreadline_functions
- vim: https://vimhelp.org/index.txt.html
- bash: `bind -p` with `INPUTRC=/dev/null`, bash 5.2.21, run in this session
- Keyboard Map: https://wicg.github.io/keyboard-map, https://developer.mozilla.org/docs/Web/API/Keyboard/getLayoutMap, https://caniuse.com/mdn-api_keyboard_getlayoutmap, https://bugs.webkit.org/show_bug.cgi?id=186680
- Screen readers: https://www.accessibility-developer-guide.com/knowledge/screen-readers/desktop/browse-focus-modes/, https://download.nvaccess.org/documentation/userGuide.html, https://adrianroselli.com/2026/01/brief-note-on-application-keyboard-shortcuts.html
