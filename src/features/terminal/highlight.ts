import { invoke } from "@tauri-apps/api/core";
import type { Terminal } from "@xterm/xterm";
import type { Endpoint } from "../../generated/Endpoint";

/** The left button in `MouseEvent.button`. */
const LEFT = 0;

/**
 * The next copy's number, one count for every terminal of the window and the Sidebar Shell. The app drops a copy that a higher number has
 * overtaken. It starts at the time, so a page that was loaded again counts on from above the last one's.
 */
let nextCopy = Date.now();

/**
 * On Windows the app writes it: the browser's own write never settles once the button was held for some seconds (#792). The app has no
 * such command elsewhere. Guard: the text is never logged, since it can be a password, and both callers keep an empty one from here, which
 * would empty the clipboard.
 */
const toClipboard = (text: string, platform: Endpoint["platform"]): Promise<void> =>
  platform === "windows" ? invoke<void>("write_clipboard_text", { text, order: nextCopy++ }) : navigator.clipboard.writeText(text);

export type Highlight = {
  /** Copies what is highlighted and clears it: false, and nothing done, with no highlight. */
  copy(): boolean;
  stop(): void;
};

/**
 * What is highlighted in one terminal, and every copy of it. The text is taken when the button is let go: the program may redraw
 * those lines while the highlight stands, and xterm would then give what is drawn there now. While `on()`, letting go copies it too.
 * `tell` hears a failed copy, never the text.
 *
 * It holds for StackADE's own highlight alone. Whose a plain drag is in a program that reads the mouse, leftDrag.ts says. Called once the terminal is open, with xterm's own element, so xterm hears each event first.
 */
export function trackHighlight(
  term: Pick<Terminal, "hasSelection" | "getSelection" | "clearSelection" | "onSelectionChange" | "textarea">,
  platform: Endpoint["platform"],
  element: HTMLElement,
  on: () => boolean,
  tell: (text: string) => void,
): Highlight {
  let live = true;
  /** Null with no highlight, and while the button that makes one is down. */
  let taken: string | null = null;
  /** Tells one highlight from the next, which can be of the same cells. */
  let made = 0;
  const take = () => {
    made++;
    taken = term.hasSelection() ? term.getSelection() : null;
  };
  const text = () => taken ?? term.getSelection();
  const write = () =>
    toClipboard(text(), platform).then(
      () => live,
      // Guard: these words alone, whatever reason the app or the browser gives (#792).
      () => {
        if (live) tell("Couldn't copy.");
        return false;
      },
    );

  const doc = element.ownerDocument;
  const onRelease = (e: MouseEvent) => {
    if (e.button !== LEFT) return;
    doc.removeEventListener("mouseup", onRelease);
    // Guard: not left to onSelectionChange alone. xterm tells nothing of a highlight of the same cells as the one before.
    take();
    // Blank cells, spaces a program drew among them, leave the clipboard as it is.
    if (on() && term.hasSelection() && text().trim() !== "") void write();
  };
  const onPress = (e: MouseEvent) => {
    if (e.button !== LEFT) return;
    made++;
    taken = null;
    // Put last again when a release was missed, behind xterm's own listener there.
    doc.removeEventListener("mouseup", onRelease);
    doc.addEventListener("mouseup", onRelease);
  };
  // xterm has just put what is drawn there now into its text field, which the menu's Copy is offered for.
  const onMenu = () => {
    if (!term.hasSelection() || !term.textarea) return;
    term.textarea.value = text();
    term.textarea.select();
  };
  // The browser's own copy: the menu's, and Ctrl+Insert's, which xterm leaves to it.
  const onCopy = (e: ClipboardEvent) => {
    if (!term.hasSelection() || !e.clipboardData) return;
    e.clipboardData.setData("text/plain", text());
    e.preventDefault();
    // xterm would put what is drawn there now in its place.
    e.stopPropagation();
  };
  element.addEventListener("mousedown", onPress);
  element.addEventListener("contextmenu", onMenu);
  element.addEventListener("copy", onCopy, true);
  // One made or cleared without the mouse.
  const change = term.onSelectionChange(take);

  return {
    copy() {
      if (!term.hasSelection()) return false;
      // Cells nothing was ever written to: no text to copy. Spaces are text here, since the person asked for them.
      if (!/[^\r\n]/.test(text())) {
        term.clearSelection();
        return true;
      }
      const which = made;
      // A highlight made since then isn't the copied one.
      void write().then((copied) => copied && which === made && term.clearSelection());
      return true;
    },
    stop() {
      live = false;
      change.dispose();
      element.removeEventListener("mousedown", onPress);
      element.removeEventListener("contextmenu", onMenu);
      element.removeEventListener("copy", onCopy, true);
      doc.removeEventListener("mouseup", onRelease);
    },
  };
}
