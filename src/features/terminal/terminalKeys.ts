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
