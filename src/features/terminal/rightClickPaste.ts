import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import { captureFailure } from "../capture/capture";
import { pasteText, type HeldLines } from "./heldPaste";

/** The right button in `MouseEvent.button`. */
const RIGHT = 2;

/**
 * "Right-click pastes" (#716): while `on()`, a right-click in `host` opens no menu. It copies the selected text and clears the
 * selection, or with none pastes the clipboard's text as Ctrl+V does. Off, the click is the menu's. `tell` hears a failure, never the
 * text. The program is no part of it: rightButton.ts keeps the button from it either way.
 *
 * Returns the stop function: after it nothing more is pasted, a read already under way included.
 */
export function takeRightClick(
  host: HTMLElement,
  term: Pick<Terminal, "focus" | "hasSelection" | "getSelection" | "clearSelection" | "input" | "paste">,
  lines: HeldLines,
  on: () => boolean,
  tell: (text: string) => void,
): () => void {
  let live = true;
  const copy = () => {
    const text = term.getSelection();
    // Only blank cells are selected: nothing to copy, and what is on the clipboard stays.
    if (text === "") return term.clearSelection();
    navigator.clipboard.writeText(text).then(
      // A selection made since then isn't the copied one.
      () => live && term.getSelection() === text && term.clearSelection(),
      () => live && tell("Couldn't copy."),
    );
  };
  const paste = () => {
    // The app reads the clipboard: the page may not, without a paste event (#720).
    invoke<string>("read_clipboard_text").then(
      // Guard: no paste of an empty text. A program that asked for bracketed paste would get the brackets alone.
      (text) => live && text !== "" && pasteText(text, term, lines),
      (e: unknown) => live && tell(`Couldn't paste: ${captureFailure(e)}`),
    );
  };
  // The menu's own event comes once a click, whether or not a program reads the mouse.
  const onMenu = (e: MouseEvent) => {
    // Guard: a menu opened with the keyboard (the Menu key) sends this event too, with no button, and stays.
    if (e.button !== RIGHT || !on()) return;
    e.preventDefault();
    // xterm would make its text field ready for the menu under the pointer.
    e.stopPropagation();
    term.focus();
    if (term.hasSelection()) copy();
    else paste();
  };
  // On the way down, so it is ahead of xterm.
  host.addEventListener("contextmenu", onMenu, true);
  return () => {
    live = false;
    host.removeEventListener("contextmenu", onMenu, true);
  };
}
