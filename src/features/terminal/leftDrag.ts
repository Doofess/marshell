import type { Terminal } from "@xterm/xterm";
import type { Endpoint } from "../../generated/Endpoint";

/** The left and the right button in `MouseEvent.button`. */
const LEFT = 0;
const RIGHT = 2;

/** The same buttons' bits in `MouseEvent.buttons`. */
const LEFT_BIT = 1;
const RIGHT_BIT = 2;

/** How far a press may move and still be a click wherever it ends, in pixels: a hand shakes. */
const CLICK_MOVES = 4;

type Press = { event: MouseEvent; dragged: boolean };

/**
 * Whose the left button is in a program that reads the mouse (#762). While `on()` ("Mouse copies and pastes") it is the program's.
 * Off, a plain press is the terminal's own selection, as xterm makes one with Shift, and the program hears of it only if it was a
 * click: once the button is up with nothing highlighted, it gets the press and the release together, where the press was. xterm
 * reports them itself, so they come in the mode and the encoding the program asked for.
 *
 * Presses with Shift or Alt, and a Ctrl+click that `opensLink` (linkClick.ts), stay as they are. `on()` is read at each press, so a
 * change reaches an open terminal at once; one that is down ends as what it began as.
 *
 * While something is highlighted the program hears no moves either: Claude Code asks for every one, and xterm clears the highlight
 * with each it reports.
 *
 * Called once the terminal is open and after trackHighlight, so a release has reached xterm's selection and taken the highlight's
 * text before it is looked at here. The caller stops it with the terminal.
 */
export function holdLeftDrag(
  term: Pick<Terminal, "modes" | "focus" | "hasSelection" | "options" | "cols" | "rows">,
  platform: Endpoint["platform"],
  element: HTMLElement,
  screen: HTMLElement,
  on: () => boolean,
  opensLink: (press: MouseEvent) => boolean,
): () => void {
  const doc = element.ownerDocument;
  const root = doc.documentElement;
  const mac = platform === "macos";
  const readsMouse = () => term.modes.mouseTrackingMode !== "none";

  /** The press that is the terminal's, until its release. */
  let press: Press | null = null;
  /** True while xterm hears an event made here, which is no press or release of the person's. */
  let making = false;
  const make = (type: "mousedown" | "mouseup", buttons: number, { clientX, clientY, ctrlKey }: MouseEvent) => {
    const { MouseEvent: Made } = doc.defaultView ?? globalThis;
    making = true;
    try {
      element.dispatchEvent(new Made(type, { bubbles: true, cancelable: true, button: LEFT, buttons, clientX, clientY, ctrlKey }));
    } finally {
      making = false;
    }
  };

  const isOurs = (e: MouseEvent) => {
    if (e.button !== LEFT || on() || !readsMouse() || e.shiftKey || e.altKey) return false;
    // On macOS a Ctrl+click is a right-click.
    if (mac && e.ctrlKey) return false;
    // Guard: a press that joins a reported button is reported. xterm reports every release until all are up, this one's too, and
    // the program would get a release without its press.
    if ((e.buttons & ~(LEFT_BIT | RIGHT_BIT)) !== 0) return false;
    return !opensLink(e);
  };

  /** The option xterm needs on macOS to select with Alt while a program reads the mouse; on for one press alone. */
  let option: boolean | undefined;
  const onPress = (e: MouseEvent) => {
    if (making) return;
    if (press && e.button !== LEFT && (e.buttons & LEFT_BIT) !== 0) {
      // rightButton.ts keeps that one.
      if (e.button === RIGHT) return;
      // Guard: another button during the drag is kept from the program too. xterm would report every move and release from then on.
      e.stopPropagation();
      // The rest of what xterm does on a press.
      e.preventDefault();
      term.focus();
      return;
    }
    if (press) lost();
    if (!isOurs(e)) return;
    // A press xterm did report whose release never came (from before the setting went off, or with Alt): the program gets its
    // release now, or it would get this drag. Where there is none, nobody hears this.
    make("mouseup", 0, e);
    press = { event: e, dragged: false };
    // What makes xterm select and report nothing. It holds for this event alone.
    Object.defineProperty(e, mac ? "altKey" : "shiftKey", { value: true });
    if (!mac) return;
    option = term.options.macOptionClickForcesSelection;
    term.options.macOptionClickForcesSelection = true;
  };
  const onPressed = (e: MouseEvent) => {
    if (press?.event !== e) return;
    if (mac) term.options.macOptionClickForcesSelection = option;
    root.addEventListener("mousemove", onDrag, true);
    doc.addEventListener("mouseup", onRelease);
  };
  // On the way down, ahead of xterm's own listeners there.
  element.addEventListener("mousedown", onPress, true);
  // Behind them, and behind trackHighlight's.
  element.addEventListener("mousedown", onPressed);

  const letGo = () => {
    press = null;
    root.removeEventListener("mousemove", onDrag, true);
    doc.removeEventListener("mouseup", onRelease);
  };
  /** The release never came here (another window or a native menu took it): the drag ends where it is, and the program hears nothing. */
  const lost = () => {
    const last = press!.event;
    letGo();
    // xterm would go on highlighting after the pointer.
    make("mouseup", 0, last);
  };
  const dragged = (now: Press, e: MouseEvent) =>
    (now.dragged ||= Math.hypot(e.clientX - now.event.clientX, e.clientY - now.event.clientY) > CLICK_MOVES);
  /** The cell an event is over, the nearest one beside the cells, as xterm reports it. */
  const cellOf = (e: MouseEvent) => {
    const box = screen.getBoundingClientRect();
    const along = (at: number, size: number, count: number) => Math.min(Math.max(Math.floor((at / size) * count), 0), count - 1);
    return along(e.clientY - box.top, box.height, term.rows) * term.cols + along(e.clientX - box.left, box.width, term.cols);
  };
  const onDrag = (e: MouseEvent) => {
    if (!press) return;
    if ((e.buttons & LEFT_BIT) === 0) lost();
    // xterm would highlight a letter, and take it back or not.
    else if (!dragged(press, e)) e.stopPropagation();
  };
  const onRelease = (e: MouseEvent) => {
    if (!press || e.button !== LEFT) return;
    const { event } = press;
    const moved = dragged(press, e);
    letGo();
    // A double click highlights a word, a triple click a line.
    if (term.hasSelection()) return;
    // Guard: a longer move that ends in the cell of the press and highlights nothing is a click too, or the press would do nothing at all.
    if (moved && cellOf(e) !== cellOf(event)) return;
    // Where the program has let the mouse go meanwhile, xterm reports neither.
    make("mousedown", LEFT_BIT, event);
    make("mouseup", 0, event);
  };

  // xterm reports a move with no button down from its element. On the way up from the screen, so its link code there has heard it.
  const onMove = (e: MouseEvent) => {
    if (e.buttons === 0 && !on() && readsMouse() && term.hasSelection()) e.stopPropagation();
  };
  const besideCells = (e: MouseEvent) => {
    if (!screen.contains(e.target as Node)) onMove(e);
  };
  screen.addEventListener("mousemove", onMove);
  element.addEventListener("mousemove", besideCells, true);

  return () => {
    letGo();
    element.removeEventListener("mousedown", onPress, true);
    element.removeEventListener("mousedown", onPressed);
    screen.removeEventListener("mousemove", onMove);
    element.removeEventListener("mousemove", besideCells, true);
  };
}
