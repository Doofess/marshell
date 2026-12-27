import { Terminal } from "@xterm/xterm";
import { vi } from "vitest";

type Listener = (e: FakeEvent) => void;
type FakeEvent = { type: string; target: Node; stopPropagation(): void; preventDefault(): void } & Record<string, unknown>;

/** As much of an element as xterm's mouse code touches, with events that go down to it and climb back as the browser's do. */
export class Node {
  readonly classList = { add() {}, remove() {} };
  ownerDocument?: { documentElement: Node };
  private readonly heard: Array<{ type: string; fn: Listener; capture: boolean }> = [];
  constructor(private readonly parent?: Node) {
    this.ownerDocument = parent?.ownerDocument;
  }
  addEventListener(type: string, fn: Listener, options?: boolean | object) {
    const capture = options === true;
    if (!this.heard.some((h) => h.type === type && h.fn === fn && h.capture === capture)) this.heard.push({ type, fn, capture });
  }
  removeEventListener(type: string, fn: Listener, options?: boolean | object) {
    const i = this.heard.findIndex((h) => h.type === type && h.fn === fn && h.capture === (options === true));
    if (i >= 0) this.heard.splice(i, 1);
  }
  contains(other: Node | undefined): boolean {
    for (let n = other; n; n = n.parent) if (n === this) return true;
    return false;
  }
  getBoundingClientRect() {
    return { left: 0, top: 0 };
  }
  /** Whether a listener called `preventDefault`. */
  fire(type: string, fields: Record<string, unknown>) {
    let stopped = false;
    const prevented = vi.fn();
    const { buttons = 0, ...rest } = fields;
    // A real event's `buttons` is a getter on its prototype, so a plain assignment to it does nothing.
    const e = Object.create({
      get buttons() {
        return buttons;
      },
    }) as FakeEvent;
    Object.assign(e, { type, target: this, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, button: 0, ...rest, stopPropagation: () => (stopped = true), preventDefault: prevented });
    const path: Node[] = [];
    for (let n: Node | undefined = this; n; n = n.parent) path.push(n);
    const pass = (nodes: Node[], capture: boolean) => {
      for (const n of nodes) {
        if (stopped) return;
        for (const h of [...n.heard]) if (h.type === type && h.capture === capture) h.fn(e);
      }
    };
    pass([...path].reverse(), true);
    pass(path, false);
    return prevented.mock.calls.length > 0;
  }
}

/** A real xterm.js whose own mouse code listens on fake elements: the document, the terminal's element, and the screen and gutter in it. */
export async function mouseTerminal(modes: string) {
  const doc = new Node();
  const html = new Node(doc);
  doc.ownerDocument = html.ownerDocument = { documentElement: html };
  const element = new Node(html);
  const screen = new Node(element);
  /** The padding around the cells and the strip under the last row: xterm's element, but not its screen. */
  const gutter = new Node(element);
  /** Another part of the window. */
  const outside = new Node(html);
  const term = new Terminal({ cols: 60, rows: 10, allowProposedApi: true });
  type Core = Record<string, unknown> & { _initGlobal(): void; bindMouse(): void; coreService: { onUserInput(listener: () => void): void } };
  const core = (term as unknown as { _core: Core })._core;
  const focus = vi.fn();
  const textarea = Object.assign(new Node(screen), { focus, select() {}, style: {} as Record<string, string>, value: "" });
  const selection = {
    selectionText: "",
    get hasSelection() {
      return selection.selectionText !== "";
    },
    enable() {},
    disable() {},
    // Off macOS xterm keeps a press with Shift for a selection and reports nothing.
    shouldForceSelection: (e: { shiftKey: boolean }) => e.shiftKey,
    clearSelection: () => (selection.selectionText = ""),
  };
  // As xterm's own selection does: anything the terminal sends for the user, a mouse report too, clears it.
  core.coreService.onUserInput(selection.clearSelection);
  Object.assign(core, {
    _document: doc,
    element,
    screenElement: screen,
    textarea,
    _mouseService: { getMouseReportCoords: (e: { col: number; row: number }) => ({ col: e.col, row: e.row, x: 0, y: 0 }) },
    _selectionService: selection,
  });
  core._initGlobal();
  core.bindMouse();
  const write = (data: string) => new Promise<void>((done) => term.write(data, done));
  await write(modes);
  const reports: string[] = [];
  term.onData((d) => reports.push(d));
  term.onBinary((d) => reports.push(d));
  const select = (text: string) => void (selection.selectionText = text);
  return { term, doc, element, screen, gutter, outside, textarea, focus, reports, write, select };
}

/** What Claude Code asks for: buttons, drags, any motion, in SGR. */
export const CLAUDE = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h";

export const at = (col: number, row = 0) => ({ col, row });
