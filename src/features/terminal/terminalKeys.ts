import { sessionShortcut } from "../../lib/appShortcuts";
import type { KeyEventLike } from "../../lib/bindings";
import type { Os } from "../../lib/keymap";

/**
 * Whether AltGr is held: the AltGraph modifier state, and nothing else. The one place the rule lives, so it can be swapped here.
 * Guard: never inferred from Ctrl and Alt together, which is Reopen's own chord; Chromium sets AltGraph only for AltGr, or for a
 * Ctrl+Alt chord the layout types a character with (docs/research/2026-12-04-altgr-detection.md).
 */
export const altGraphHeld = (e: { getModifierState?(key: string): boolean }): boolean => e.getModifierState?.("AltGraph") === true;

/** A key press as the terminal's key handler sees it. */
export type TerminalKeyEvent = KeyEventLike & { type: string; getModifierState?(key: string): boolean };

/**
 * Who an app shortcut pressed in the terminal belongs to, or null when the key is no app shortcut (or not a key press).
 * - "app": the terminal doesn't type it, and the window acts on it.
 * - "terminal": it was pressed with AltGr, which types a character on some layouts (AltGr+Shift+T, AltGr+Shift+N), so the
 *   terminal keeps it and the window must not hear it.
 */
export function shortcutOwner(e: TerminalKeyEvent, os: Os): "app" | "terminal" | null {
  if (e.type !== "keydown" || sessionShortcut(e, os) === null) return null;
  return altGraphHeld(e) ? "terminal" : "app";
}

/** A character a Latin layout types: a Latin letter, accented or not, or ASCII. */
const LATIN = /^[\x20-\x7e\p{Script=Latin}]$/u;
/** Windows' own name for the V key (VK_V), which a synthetic key carries even when it names no physical key, and on every layout. */
const KEY_CODE_V = 86;

/**
 * Whether the key is V. By its letter, so a dictation tool's synthetic Ctrl+V counts on Dvorak and similar layouts (the owner's
 * exception of 2026-12-10 to PLAN §7's by-position rule). Only where the layout's letter isn't Latin (Hebrew, Cyrillic) is it the
 * physical V key, or the V key code: on Dvorak the key in QWERTY's V position is K, and Ctrl+K is the program's.
 */
function isV(e: KeyEventLike): boolean {
  const key = e.key ?? "";
  if (key === "v" || key === "V") return true;
  if (key === "Dead" || LATIN.test(key)) return false;
  return e.code === "KeyV" || e.keyCode === KEY_CODE_V;
}

/**
 * Takes Ctrl+V and Ctrl+Shift+V from the program in the terminal: true when xterm must not see the key. Windows and Linux only;
 * macOS pastes with ⌘V, and its Ctrl+V is the program's. A key pressed with AltGr is the character it types.
 * - Ctrl+V is the terminal's paste: xterm would send ^V and cancel the key. Kept from xterm and not cancelled, it runs the
 *   browser's own paste, whose event xterm (text) and TerminalView (an image) already hear.
 *   Guard: never call preventDefault here, which would stop that paste.
 * - Ctrl+Shift+V does nothing (the owner's ruling of 2026-12-10). Guard: cancelled, because Chromium pastes on it too.
 */
export function takePasteKey(e: TerminalKeyEvent & Pick<Event, "preventDefault" | "stopPropagation">, os: Os): boolean {
  if (e.type !== "keydown" || os === "mac" || altGraphHeld(e)) return false;
  if (!e.ctrlKey || e.altKey || e.metaKey || !isV(e)) return false;
  if (e.shiftKey) e.preventDefault();
  // The window doesn't hear Ctrl+V, as when xterm cancelled it.
  else e.stopPropagation();
  return true;
}
