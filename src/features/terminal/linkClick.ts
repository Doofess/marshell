import type { ILinkHandler, ILinkProvider, Terminal } from "@xterm/xterm";
import type { Endpoint } from "../../generated/Endpoint";
import { modifierHeld, opensWeb } from "./urlLinks";

type Press = Pick<MouseEvent, "button" | "buttons" | "ctrlKey" | "metaKey" | "shiftKey">;

/** `overLink`: the pointer is on a link StackADE opens. `readsMouse`: the program asked for the mouse. `held`: the last press was StackADE's. */
type Now = { platform: Endpoint["platform"]; overLink: boolean; readsMouse: boolean; held: boolean };

/** The left and the right button's bits in `MouseEvent.buttons`. */
const LEFT = 1;
const RIGHT = 2;

/** Whether a press is StackADE's alone: a Ctrl+click (Cmd+click on macOS) on a link it opens, in a program that reads the mouse. */
export function holdsPress(press: Press, now: Now): boolean {
  if (!now.readsMouse) return false;
  // Another button during a held press is held with it: reporting one makes xterm report every release until all are up, the
  // held press's too, and the program would get a release without its press.
  if (press.button !== 0) return now.held && (press.buttons & LEFT) !== 0;
  // For the same reason a press that joins a reported button is reported: its release will be. The right one never is (rightButton.ts).
  if ((press.buttons & ~(LEFT | RIGHT)) !== 0) return false;
  // Off macOS xterm keeps a press with Shift for a selection and reports nothing.
  if (press.shiftKey && now.platform !== "macos") return false;
  return now.overLink && modifierHeld(now.platform, press);
}

/**
 * Keeps a Ctrl+click on a link from a program that reads the mouse. xterm reports the click to the program and activates the
 * link too, so one that opens links itself, as Claude Code does, opened the address a second time (#369).
 *
 * The links say through their own `hover` and `leave` when the pointer is on one, which is also when xterm would activate it. A
 * link whose provider hasn't answered yet is no link to either: StackADE opens nothing and the program gets the whole click.
 */
export function holdLinkClicks(platform: Endpoint["platform"]) {
  let overLink = false;
  let held = false;
  return {
    /** Whether a click held with these keys opens the link under the pointer. */
    opens: (press: Pick<MouseEvent, "ctrlKey" | "metaKey">): boolean => overLink && modifierHeld(platform, press),
    /** The provider, whose links all open in StackADE. */
    provider: (inner: ILinkProvider): ILinkProvider => ({
      provideLinks: (y, callback) =>
        inner.provideLinks(y, (links) =>
          callback(
            links?.map((link) => ({
              ...link,
              hover(event, text) {
                overLink = true;
                link.hover?.(event, text);
              },
              leave(event, text) {
                overLink = false;
                link.leave?.(event, text);
              },
            })),
          ),
        ),
    }),
    /** The handler of the links a program draws (OSC 8), which can name an address StackADE doesn't open. */
    handler: (inner: ILinkHandler): ILinkHandler => ({
      ...inner,
      hover(event, text, range) {
        overLink = opensWeb(text);
        inner.hover?.(event, text, range);
      },
      leave(event, text, range) {
        overLink = false;
        inner.leave?.(event, text, range);
      },
    }),
    /**
     * Listens on xterm's screen element, once the terminal is open: xterm's link code hears the press there first, and what
     * reports it listens further out. xterm starts to listen for the release and the drag only when it reports a press, so
     * holding the press holds all of them, wherever the button comes up. The listener goes with the element.
     */
    attach(term: Pick<Terminal, "modes" | "focus" | "clearSelection">, screen: HTMLElement): void {
      screen.addEventListener("mousedown", (e) => {
        held = holdsPress(e, { platform, overLink, readsMouse: term.modes.mouseTrackingMode !== "none", held });
        if (!held) return;
        e.stopPropagation();
        // The rest of what xterm does on a press it reports.
        e.preventDefault();
        term.focus();
        term.clearSelection();
      });
    },
  };
}
