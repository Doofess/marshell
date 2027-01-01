import type { Terminal } from "@xterm/xterm";
import type { Endpoint } from "../../generated/Endpoint";

/** The right button in `MouseEvent.button`. */
const RIGHT = 2;

/** The buttons' bits in `MouseEvent.buttons`. */
const LEFT_BIT = 1;
const RIGHT_BIT = 2;
const MIDDLE_BIT = 4;

/**
 * Keeps the right button from a program that reads the mouse, so a right-click is StackADE's alone: it opens the menu, or with
 * "Mouse copies and pastes" on it pastes (rightClickPaste.ts). xterm reports the button to the program too, and Claude Code pastes on
 * its release (#370).
 *
 * Called once the terminal is open, so xterm's own listeners come first. The menu's own event passes untouched: xterm answers it
 * as it does with no program reading the mouse, and the browser opens the menu.
 */
export function holdRightButton(term: Pick<Terminal, "modes" | "focus">, platform: Endpoint["platform"], element: HTMLElement, screen: HTMLElement): void {
  const readsMouse = () => term.modes.mouseTrackingMode !== "none";
  const onPress = (e: MouseEvent) => {
    if (e.button !== RIGHT || !readsMouse()) return;
    e.stopPropagation();
    // The rest of what xterm does on a press. The selection stays, for the menu's Copy.
    e.preventDefault();
    term.focus();
  };
  // On the way up from the screen, so xterm's link code there has heard the press, as it does with no program reading the mouse.
  screen.addEventListener("mousedown", onPress);
  // xterm reports a press beside the cells too (the padding, the strip under the last row), from the element itself: only a
  // listener on the way down is ahead of it there.
  element.addEventListener("mousedown", (e) => !screen.contains(e.target as Node) && onPress(e), true);

  // From a press it reports until a release that leaves no button down, xterm listens on the document and reports every release
  // and drag, the right button's too. For as long, these stand just in front of the document, where every other element has already
  // heard the event. A release the native menu swallows leaves xterm listening, and these with it.
  const root = element.ownerDocument.documentElement;
  const letGo = () => {
    root.removeEventListener("mouseup", onRelease);
    root.removeEventListener("mousemove", onMove);
  };
  const onRelease = (e: MouseEvent) => {
    // The program turned the mouse off, and xterm stopped listening.
    if (!readsMouse()) return letGo();
    if (e.button === RIGHT) return e.stopPropagation();
    const others = e.buttons & ~RIGHT_BIT;
    // xterm never hears the right button's release, so with that one still down it would listen on: it is told of the others only.
    if (others !== e.buttons) Object.defineProperty(e, "buttons", { value: others });
    if (others === 0) letGo();
  };
  const onMove = (e: MouseEvent) => {
    if (!readsMouse()) return letGo();
    // xterm names a drag by the left button, then the middle one, then the right.
    if ((e.buttons & (LEFT_BIT | MIDDLE_BIT | RIGHT_BIT)) === RIGHT_BIT) e.stopPropagation();
  };
  // Hears only the presses xterm heard: the right button's, and a Ctrl+click on a link (linkClick.ts), are stopped before.
  element.addEventListener("mousedown", (e) => {
    // Off macOS xterm keeps a press with Shift for a selection and reports nothing.
    if (!readsMouse() || (e.shiftKey && platform !== "macos")) return;
    root.addEventListener("mouseup", onRelease);
    root.addEventListener("mousemove", onMove);
  });
}
