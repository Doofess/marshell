# AltGr or plain Ctrl+Alt: what a keydown handler can tell (2026-12-04)

Question (spec #284, tickets #286 and #289): in xterm.js 6 inside Tauri 2's WebView2 on Windows 11, how does a keydown handler tell a real AltGr press from a plain left Ctrl+Alt(+Shift) press, so a guard that leaves AltGr keys to the terminal does not swallow Reopen (Ctrl+Shift+Alt+T) and Next unread (Ctrl+Shift+Alt+N)?

Related notes: `2026-11-10-browser-tab-live-check.md` (finding 18 and the AltGr row: on this PC's layout Right Alt+Shift+T arrived as Alt+Shift+T, no Ctrl, `AltGraph` false; AltGr never seen live). This note explains why, and adds the left-Ctrl+Alt case.

## Answer

1. **`getModifierState('AltGraph')` is the only discriminator, and a plain Ctrl+Alt does not set it on a layout without AltGr.** On such a layout (US, UK, Hebrew) Chromium reports `ctrlKey` true, `altKey` true, `shiftKey` as held, `AltGraph` false, for left or right Alt.
2. **On a layout that has AltGr, a physical AltGr press reports `AltGraph` true and (current Chromium source) `ctrlKey` false and `altKey` false.** Chromium's Windows code sets AltGraph from the Right Alt key, only if the active layout has any Ctrl+Alt character (German, Polish and French do). The synthetic left Ctrl Windows adds is dropped from the flags. A shortcut test that requires `ctrlKey && altKey` then does not match AltGr at all; the `AltGraph` check is a second line of defence, and it is needed if a build reports both.
3. **A left Ctrl+Alt+Shift chord also reads as AltGr, but only when the layout types a character for that exact key with Ctrl+Alt(+Shift).** Probed on this PC: Polish Programmers types Ń on Ctrl+Alt+Shift+N, so Ctrl+Shift+Alt+N (any Alt key) reads `AltGraph` true, ctrl/alt false there. T has no character on US, German, Polish or French, so Ctrl+Shift+Alt+T never reads as AltGr. N has none on US, German or French.
4. **xterm.js 6.0.0 has no AltGr detection that runs before the custom handler.** `_keyDown` calls the handler first (line 1025). xterm's own Windows test, `_isThirdLevelShift`, treats any `altKey && ctrlKey` as AltGr, and is a looser rule than Chromium's; do not copy it.

**Recommended rule:** treat a keydown as AltGr when `e.getModifierState("AltGraph")` is true, and only then. Never infer AltGr from `ctrlKey && altKey`. With that rule, Reopen and Next unread fire on every press on US-type layouts, and on German, French and Polish for T. Next unread (N) is given to the terminal on the Polish layout, which is correct, because the OS types Ń for that chord.

## Findings

### 1. Chromium sets AltGraph only for Right Alt on an AltGr layout, or for a Ctrl+Alt chord that types a character (documented, Chromium `main` fetched 2026-12-04)

Source: `https://chromium.googlesource.com/chromium/src/+/refs/heads/main/` plus the path below. WebView2 runtime on this PC is 158.0.4370.45 (this PC: `reg query` of the EdgeUpdate client key, `pv`). The Chromium tag for that build could not be fetched (the Edge build number is not a Chromium tag), so main is the nearest source: line numbers may drift in the shipped build.

- `ui/events/win/events_win_utils.cc` lines 449-460, `GetModifiersFromKeyState()`: `if (IsAltRightPressed() && PlatformKeyMap::UsesAltGraph()) modifiers |= EF_ALTGR_DOWN; else { Ctrl -> EF_CONTROL_DOWN; Alt -> EF_ALT_DOWN }`. So with a real AltGr on an AltGr layout, Ctrl and Alt are not set; only AltGr. The comment at 456-458 says these flags "may be overridden on KeyEvents for printable characters generated using AltGraph simulated via Control+Alt".
- `ui/events/keycodes/platform_key_map_win.cc` lines 362-367 `UsesAltGraph()` returns `has_alt_graph_`; lines 400-416: while building a table for the active layout with `ToUnicodeEx`, `has_alt_graph_ = true` as soon as any key with Ctrl+Alt held yields one printable character. So it depends on the active layout, as asked: a layout with no Ctrl+Alt character never gets AltGraph.
- Same file, line 301: `VKEY_MENU` with the extended flag (Right Alt) becomes `DomKey::ALT_GRAPH` only if `has_alt_graph_`. Without it Right Alt is plain `Alt` (matches the 2026-11-10 live row).
- Same file, lines 308-328 and 355-359: for a keydown, the lookup tries the key with the current Ctrl+Alt+Shift flags first; if that finds a printable character and the flags include Ctrl and Alt, `ReplaceControlAndAltWithAltGraph` clears Ctrl and Alt and sets AltGraph. A left Ctrl+Alt chord is therefore turned into AltGraph exactly when the layout types something for it. The caller is `ui/events/win/events_win_utils.cc` line 520 (`KeyEventFromMSG`); `ui/events/event.cc` lines 956-959 does the same in `KeyEvent::InitializeNative`.
- `ui/events/blink/blink_event_util.cc` line 290-291 maps `EF_ALTGR_DOWN` to `kAltGrKey`; `third_party/blink/renderer/core/events/ui_event_with_key_state.cc` line 122 maps `getModifierState("AltGraph")` to `kAltGrKey`. Blink adds no Ctrl/Alt back (`keyboard_event.cc`, `keyboard_event_manager.cc`: no AltGr handling found).
- Not found: a Chromium test or bug page confirming `ctrlKey`/`altKey` false for AltGr in the shipped WebView2 158 build; older Chromium builds are reported to give both true, which I did not verify. Hence the rule above does not depend on Ctrl/Alt being false.

### 2. Which characters a layout types with Ctrl+Alt (this PC, probe)

Method: `LoadKeyboardLayout(klid, KLF_NOTELLSHELL)` into a throwaway PowerShell process (not activated, no window, the active layout and the owner's session untouched), then `ToUnicodeEx` with no-state-change flag and a synthetic key state of Ctrl+Alt (no Shift, then Shift) for VK A-Z. This repeats the table Chromium builds in finding 1. Windows 11 10.0.26300; installed layouts here: US (00000409) and Hebrew only, so the other three were loaded just for the probe.

| Layout | Ctrl+Alt+letter types | Ctrl+Alt+Shift+letter types |
|---|---|---|
| US 00000409 | nothing | nothing |
| German 00000407 | E=€ M=µ Q=@ | nothing |
| French 0000040C | E=€ | nothing |
| Polish Programmers 00000415 | A ą, C ć, E ę, L ł, N ń, O ó, S ś, U €, X ź, Z ż | A Ą, C Ć, E Ę, L Ł, N Ń, O Ó, S Ś, X Ź, Z Ż |

So: T is untouched everywhere here; N is taken only on Polish (any Alt key, since the lookup is by Ctrl+Alt+Shift flags). German (Q, E, M) and Polish need the AltGr press itself (Right Alt) to set AltGraph for every key, as in finding 1.

### 3. Plain left Ctrl+Alt+Shift on a layout without AltGr (this PC, documented)

`UsesAltGraph()` is false for US, so `GetModifiersFromKeyState` takes the else branch: `ctrlKey`, `altKey`, `shiftKey` true, `AltGraph` false, for either Alt key. The 2026-11-10 live check saw this with a real keyboard on this layout (Right Alt+Shift+T arrived as Alt+Shift+T). Left Ctrl+Alt+Shift was not recorded live there.

### 4. xterm.js 6.0.0 (lockfile `pnpm-lock.yaml` line 1440, `@xterm/xterm@6.0.0`; source from the `6.0.0` tag of xtermjs/xterm.js, fetched 2026-12-04)

- `src/browser/CoreBrowserTerminal.ts` lines 378-380: keydown/keyup/keypress listeners on the textarea, capture phase.
- Line 1021-1027 `_keyDown`: `this._customKeyEventHandler(event) === false` returns first, before the composition helper, before `evaluateKeyboardEvent` and before any AltGr test. Keyup (line 1122) and keypress (line 1149, only when keydown was not handled) call it too. So a handler returning false for Ctrl+Shift+Alt+T leaves xterm's own AltGr logic untouched: it never runs for that key.
- Lines 1105-1109 `_isThirdLevelShift`: Windows is third-level when `ev.altKey && ev.ctrlKey && !ev.metaKey` or `ev.getModifierState('AltGraph')`. That is xterm's "AltGr" on Windows: it equates plain Ctrl+Alt with AltGr. It is used at line 1057 (keydown: returns without sending, so a printable key is left to keypress) and line 1166 (keypress: types the character despite alt/ctrl). It is a typing heuristic, not a way to tell the two apart.
- Line 1039: a keydown whose `event.key` is `Dead` or `AltGraph` sets `_unprocessedDeadKey`. That `key === "AltGraph"` is the key event of the Right Alt key itself, not of the following letter.
- `src/common/input/Keyboard.ts` lines 308 and 357: letters with Ctrl are encoded only when Alt is not held; no AltGr test.

### 5. UI Events spec

- `https://w3c.github.io/uievents-key/` §3.2: AltGraph is "The Alternate Graphics (AltGr or AltGraph) key ... used enable the ISO Level 3 shift modifier". No Windows note there.
- `https://w3c.github.io/uievents/` §4.3.1 (`#keys-modifiers`): "Some operating systems simulate the AltGraph modifier key with the combination of the Alt and Control modifier keys." and "Implementations are encouraged to use the AltGraph modifier key." The spec does not say whether ctrlKey/altKey stay true next to AltGraph; I read 0-200000 of 272893 characters only.

## What is not settled

- Real-keyboard values in WebView2 158 for physical AltGr (German or Polish layout), including whether `ctrlKey`/`altKey` are false or true next to `AltGraph` true. This PC has no AltGr layout, so the keyboard cannot produce it, and injecting keys would need a focused window (not done).
- Left Ctrl+Alt+Shift+N on a Polish layout: expected `AltGraph` true, ctrl/alt false.
- Left Ctrl+Alt+Shift+T and +N on this US layout: expected ctrl, alt, shift true, `AltGraph` false.
- Holding Ctrl and then AltGr: per finding 1 Ctrl is dropped from the flags on an AltGr layout (untested).
- Source is Chromium `main`, not the 158 tag.

## For the owner's live check

Log `ctrlKey, altKey, shiftKey, getModifierState('AltGraph'), key, code` on keydown for: (a) left Ctrl+Alt+Shift+T and +N on the layout in use; (b) with a German or Polish layout switched on (Win+Space), the same chords, then right Alt (AltGr)+Shift+T and +N, and AltGr+Q/L as a control. Expected AltGr rows: `AltGraph` true.
