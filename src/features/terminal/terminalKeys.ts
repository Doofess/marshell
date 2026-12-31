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

/**
 * Whether the key is C or V. By its letter, so a dictation tool's synthetic Ctrl+V counts on Dvorak and similar layouts (the owner's
 * exception of 2026-12-10 to PLAN §7's by-position rule). Only where the layout's letter isn't Latin (Hebrew, Cyrillic) is it the
 * physical key, or its key code: on Dvorak the key in QWERTY's V position is K, and Ctrl+K is the program's.
 */
function isLetter(e: KeyEventLike, letter: "C" | "V"): boolean {
  const key = e.key ?? "";
  if (key.toUpperCase() === letter) return true;
  if (key === "Dead" || LATIN.test(key)) return false;
  // The letter's code is also Windows' own name for its key (VK_V), which a synthetic key carries even when it names no physical
  // key, and on every layout.
  return e.code === `Key${letter}` || e.keyCode === letter.charCodeAt(0);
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
  if (!e.ctrlKey || e.altKey || e.metaKey || !isLetter(e, "V")) return false;
  if (e.shiftKey) e.preventDefault();
  // The window doesn't hear Ctrl+V, as when xterm cancelled it.
  else e.stopPropagation();
  return true;
}

/**
 * Ctrl+C (⌘C on macOS) with a highlight, for one terminal's key handler: true when xterm must not see the key. `copy` copies the
 * highlight and says whether there was one (highlight.ts); with none the key is the program's, untouched.
 *
 * Guard: a key that copied is kept from the program until it comes up. The highlight is gone by then, so its repeats would interrupt
 * the program, or type the letter once Ctrl was let go first.
 */
export function copyKey(os: Os, copy: () => boolean): (e: TerminalKeyEvent & { repeat?: boolean } & Pick<Event, "preventDefault" | "stopPropagation">) => boolean {
  let copied = false;
  const copies = (e: TerminalKeyEvent) => {
    const [held, other] = os === "mac" ? [e.metaKey, e.ctrlKey] : [e.ctrlKey, e.metaKey];
    return held && !other && !e.altKey && !e.shiftKey && !altGraphHeld(e) && copy();
  };
  return (e) => {
    if (!isLetter(e, "C")) return false;
    if (e.type === "keyup") copied = false;
    if (e.type !== "keydown") return false;
    if (!(copied && e.repeat)) copied = copies(e);
    if (!copied) return false;
    // Guard: cancelled, or the browser runs a copy of its own and types the letter. The window doesn't hear it, as when xterm cancels it.
    e.preventDefault();
    e.stopPropagation();
    return true;
  };
}
