import { Terminal } from "@xterm/xterm";
import { vi } from "vitest";

type Listener = (e: FakeEvent) => void;
type FakeEvent = { type: string; target: Node; stopPropagation(): void; stopImmediatePropagation(): void; preventDefault(): void } & Record<string, unknown>;

/** The cells' size in pixels, as xterm measures them here. */
const CELL = { width: 10, height: 20 };

/** As much of an element as xterm touches, with events that go down to it and climb back as the browser's do. */
export class Node {
  readonly classList = { add() {}, remove() {} };
  readonly style: Record<string, string> = {};
  ownerDocument?: { documentElement: Node };
  value = "";
  private readonly children: Node[] = [];
  private readonly heard: Array<{ type: string; fn: Listener; capture: boolean }> = [];
  constructor(private parent?: Node) {
    this.ownerDocument = parent?.ownerDocument;
  }
  focus() {}
  select() {}
  setAttribute() {}
  appendChild(child: Node) {
    // A document fragment goes in as what it holds.
    if (child instanceof Fragment) return child.children.splice(0).forEach((c) => this.appendChild(c));
    child.parent = this;
    this.children.push(child);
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
    return { left: 0, top: 0, width: 60 * CELL.width, height: 10 * CELL.height };
  }
  /** An event the code under test made itself. */
  dispatchEvent(e: { type: string; bubbles?: boolean }) {
    return !this.fire(e.type, { ...e, bubbles: e.bubbles === true });
  }
  /** Whether a listener called `preventDefault`. */
  fire(type: string, fields: Record<string, unknown>) {
    let stopped = false;
    let stoppedHere = false;
    const prevented = vi.fn();
    const { buttons = 0, ...rest } = fields;
    // A real event's `buttons` is a getter on its prototype, so a plain assignment to it does nothing.
    const e = Object.create({
      get buttons() {
        return buttons;
      },
    }) as FakeEvent;
    Object.assign(e, { type, target: this, ctrlKey: false, metaKey: false, shiftKey: false, altKey: false, button: 0, detail: 1, timeStamp: 0, ...rest });
    Object.assign(e, { stopPropagation: () => (stopped = true), stopImmediatePropagation: () => (stopped = stoppedHere = true), preventDefault: prevented });
    const path: Node[] = [];
    for (let n: Node | undefined = this; n; n = n.parent) path.push(n);
    const pass = (nodes: Node[], capture: boolean) => {
      for (const n of nodes) {
        if (stopped) return;
        for (const h of [...n.heard]) if (!stoppedHere && h.type === type && h.capture === capture) h.fn(e);
      }
    };
    pass([...path].reverse(), true);
    pass(fields.bubbles === false ? [this] : path, false);
    return prevented.mock.calls.length > 0;
  }
}

class Fragment extends Node {}

/** Stands in for the parts of xterm that draw: any call or field of it is itself again. */
const drawing: unknown = new Proxy(() => {}, { get: (_t, key) => (key === "then" ? undefined : key === Symbol.toPrimitive ? () => 0 : drawing), apply: () => drawing });

/** What the browser gives xterm. Nothing is drawn, and a drag held past the edge doesn't scroll. */
const BROWSER = {
  getComputedStyle: () => ({ getPropertyValue: () => "0" }),
  requestAnimationFrame: () => 1,
  cancelAnimationFrame() {},
  setInterval: () => 1,
  clearInterval() {},
  MouseEvent: class {
    constructor(readonly type: string, init: object) {
      Object.assign(this, init);
    }
  },
};

type Place = { clientX: number; clientY: number };

const within = (n: number, least: number, most: number) => Math.min(Math.max(n, least), most);

type Make = (ctor: { prototype: object }, ...args: unknown[]) => unknown;

/**
 * A real xterm.js opened on fake elements: its own mouse, key, clipboard and selection code run as they do in the window, and only
 * what draws or measures is a stand-in. `at` gives a mouse event the place of a cell.
 */
export async function mouseTerminal(modes: string) {
  const doc = new Node();
  const html = new Node(doc);
  Object.assign(doc, {
    documentElement: html,
    defaultView: BROWSER,
    createElement: () => new Node(html),
    createDocumentFragment: () => new Fragment(),
  });
  doc.ownerDocument = html.ownerDocument = doc as unknown as { documentElement: Node };
  const host = new Node(html);
  const term = new Terminal({ cols: 60, rows: 10, allowProposedApi: true });
  type Core = { _instantiationService: { createInstance: Make } };
  const services = (term as unknown as { _core: Core })._core._instantiationService;
  const make = services.createInstance.bind(services);
  // xterm's classes have no names in its bundle: each is known by a method of its own.
  services.createInstance = (ctor, ...args) => {
    const has = (method: string) => method in ctor.prototype;
    if (has("shouldForceSelection") || has("compositionupdate")) return make(ctor, ...args);
    if (has("getMouseReportCoords")) {
      return {
        // As xterm has it: a place beside the cells counts for the nearest one.
        getMouseReportCoords: (e: Place) => {
          const [x, y] = [within(e.clientX, 0, 60 * CELL.width - 1), within(e.clientY, 0, 10 * CELL.height - 1)];
          return { col: Math.floor(x / CELL.width), row: Math.floor(y / CELL.height), x, y };
        },
        // For a selection, from the middle of a cell on it is the next one.
        getCoords: (e: Place) => [within(Math.ceil((e.clientX + CELL.width / 2) / CELL.width), 1, 61), within(Math.ceil(e.clientY / CELL.height), 1, 10)],
      };
    }
    if (has("hasRenderer")) {
      const dimensions = { css: { cell: CELL, canvas: { width: 60 * CELL.width, height: 10 * CELL.height } }, device: { cell: CELL } };
      return new Proxy({}, { get: (_t, key) => (key === "dimensions" ? dimensions : drawing) });
    }
    // No link under the pointer: a double click selects a word.
    if (has("currentLink")) return new Proxy({}, { get: (_t, key) => (key === "currentLink" ? undefined : drawing) });
    if (has("isFocused")) return { window: BROWSER, isFocused: true, dpr: 1, dispose() {} };
    return drawing;
  };
  const outer = globalThis as { window?: unknown };
  const before = outer.window;
  outer.window = { document: doc };
  try {
    term.open(host as unknown as HTMLElement);
  } finally {
    if (before === undefined) delete outer.window;
    else outer.window = before;
  }
  const element = term.element as unknown as Node;
  const textarea = term.textarea as unknown as Node;
  const screen = (term as unknown as { _core: { screenElement: Node } })._core.screenElement;
  /** The padding around the cells and the strip under the last row: xterm's element, but not its screen. */
  const gutter = new Node(element);
  /** Another part of the window. */
  const outside = new Node(html);
  const focus = vi.fn();
  textarea.focus = focus;
  const write = (data: string) => new Promise<void>((done) => term.write(data, done));
  await write(modes);
  const reports: string[] = [];
  term.onData((d) => reports.push(d));
  term.onBinary((d) => reports.push(d));
  /** Writes `text` at the top left and selects it, as a program of ours would: no mouse. */
  const select = async (text: string) => {
    await write(`\x1b[H${text}`);
    term.select(0, 0, text.length);
  };
  /** A drag of the left button, pressed and let go on the cells' edges `from` and `to`. */
  const drag = (from: ReturnType<typeof at>, to: ReturnType<typeof at>, over: Record<string, unknown> = {}) => {
    screen.fire("mousedown", { ...from, ...over, buttons: 1 });
    screen.fire("mousemove", { ...to, ...over, buttons: 1 });
    screen.fire("mouseup", { ...to, ...over });
  };
  return { term, doc, host, element, screen, gutter, outside, textarea, focus, reports, write, select, drag };
}

/** What Claude Code asks for: buttons, drags, any motion, in SGR. */
export const CLAUDE = "\x1b[?1000h\x1b[?1002h\x1b[?1003h\x1b[?1006h";

export const at = (col: number, row = 0) => ({ clientX: col * CELL.width, clientY: row * CELL.height + CELL.height / 2 });
