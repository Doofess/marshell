import { vi } from "vitest";

/**
 * Just enough of a DOM, as globals, for React's own client renderer to mount a whole window in node: the tree it builds and
 * the calls the app's effects make, with nothing laid out. For what only React's scheduler can show; everything else is
 * tested through `renderToStaticMarkup` or `mountHook`.
 */
export class FakeNode {
  childNodes: FakeNode[] = [];
  parentNode: FakeNode | null = null;
  nodeValue: string | null = null;
  namespaceURI = "http://www.w3.org/1999/xhtml";
  private attributes = new Map<string, string>();
  style: Record<string, unknown> = { setProperty() {}, removeProperty() {}, getPropertyValue: () => "" };
  dataset: Record<string, string> = {};
  classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
  value = "";
  clientWidth = 1400;
  clientHeight = 900;
  offsetWidth = 1400;
  offsetHeight = 900;
  scrollTop = 0;
  scrollHeight = 0;

  constructor(
    readonly nodeType: number,
    readonly nodeName: string,
    readonly ownerDocument: any,
  ) {}

  get tagName() {
    return this.nodeName;
  }
  get firstChild(): FakeNode | null {
    return this.childNodes[0] ?? null;
  }
  get lastChild(): FakeNode | null {
    return this.childNodes[this.childNodes.length - 1] ?? null;
  }
  get nextSibling(): FakeNode | null {
    const siblings = this.parentNode?.childNodes;
    return siblings?.[siblings.indexOf(this) + 1] ?? null;
  }
  get textContent(): string {
    return this.nodeType === 3 ? (this.nodeValue ?? "") : this.childNodes.map((c) => (c.nodeType === 8 ? "" : c.textContent)).join("");
  }
  set textContent(text: string) {
    this.childNodes = [];
    if (text !== "") this.appendChild(this.ownerDocument.createTextNode(text));
  }
  appendChild(child: FakeNode) {
    return this.insertBefore(child, null);
  }
  insertBefore(child: FakeNode, before: FakeNode | null) {
    child.parentNode?.removeChild(child);
    const at = before ? this.childNodes.indexOf(before) : -1;
    if (at < 0) this.childNodes.push(child);
    else this.childNodes.splice(at, 0, child);
    child.parentNode = this;
    return child;
  }
  removeChild(child: FakeNode) {
    this.childNodes.splice(this.childNodes.indexOf(child), 1);
    child.parentNode = null;
    return child;
  }
  setAttribute(name: string, value: string) {
    this.attributes.set(name, String(value));
  }
  setAttributeNS(_ns: string, name: string, value: string) {
    this.setAttribute(name, value);
  }
  getAttribute(name: string) {
    return this.attributes.get(name) ?? null;
  }
  hasAttribute(name: string) {
    return this.attributes.has(name);
  }
  removeAttribute(name: string) {
    this.attributes.delete(name);
  }
  removeAttributeNS(_ns: string, name: string) {
    this.attributes.delete(name);
  }
  /** A canvas, asked for the width of a terminal's cell. */
  getContext() {
    return { font: "", measureText: () => ({ width: 8, fontBoundingBoxAscent: 12, fontBoundingBoxDescent: 4, actualBoundingBoxAscent: 12, actualBoundingBoxDescent: 4 }) };
  }
  addEventListener() {}
  removeEventListener() {}
  dispatchEvent() {
    return true;
  }
  focus() {}
  blur() {}
  select() {}
  scrollIntoView() {}
  contains(other: unknown) {
    return other === this;
  }
  querySelector() {
    return null;
  }
  querySelectorAll() {
    return [];
  }
  closest() {
    return null;
  }
  matches() {
    return false;
  }
  getRootNode() {
    return this.ownerDocument;
  }
  getBoundingClientRect() {
    return { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0, x: 0, y: 0 };
  }
  getClientRects() {
    return [];
  }
}

/** Puts the DOM's globals in place and returns its document. Call it before React's client renderer is imported. */
export function installFakeDom(): any {
  const doc: any = new FakeNode(9, "#document", null);
  const text = (nodeType: number, name: string, value: string) => Object.assign(new FakeNode(nodeType, name, doc), { nodeValue: value });
  doc.createElement = (tag: string) => new FakeNode(1, tag.toUpperCase(), doc);
  doc.createElementNS = (ns: string, tag: string) => Object.assign(new FakeNode(1, tag, doc), { namespaceURI: ns });
  doc.createTextNode = (value: string) => text(3, "#text", value);
  doc.createComment = (value: string) => text(8, "#comment", value);
  doc.documentElement = doc.createElement("html");
  doc.head = doc.createElement("head");
  doc.body = doc.createElement("body");
  doc.activeElement = doc.body;
  doc.getElementById = () => null;
  doc.hasFocus = () => true;
  class Observer {
    observe() {}
    unobserve() {}
    disconnect() {}
  }
  const timers = {
    setTimeout: (run: () => void, ms?: number) => setTimeout(run, ms),
    clearTimeout: (id: any) => clearTimeout(id),
    requestAnimationFrame: (run: (now: number) => void) => setTimeout(() => run(0), 16),
    cancelAnimationFrame: (id: any) => clearTimeout(id),
  };
  const view = {
    getComputedStyle: () => ({ direction: "ltr", getPropertyValue: () => "" }),
    matchMedia: () => ({ matches: false, addEventListener() {}, removeEventListener() {} }),
    ResizeObserver: Observer,
    MutationObserver: Observer,
    IntersectionObserver: Observer,
  };
  const win: any = {
    ...timers,
    ...view,
    document: doc,
    event: undefined,
    innerWidth: 1400,
    innerHeight: 900,
    devicePixelRatio: 1,
    location: { protocol: "http:", hostname: "localhost", port: "1420" },
    addEventListener() {},
    removeEventListener() {},
    HTMLIFrameElement: class {},
  };
  doc.defaultView = win;
  const globals = {
    ...view,
    requestAnimationFrame: timers.requestAnimationFrame,
    cancelAnimationFrame: timers.cancelAnimationFrame,
    window: win,
    document: doc,
    Node: FakeNode,
    Element: FakeNode,
    HTMLElement: FakeNode,
    HTMLIFrameElement: win.HTMLIFrameElement,
    localStorage: { getItem: () => null, setItem() {}, removeItem() {} },
  };
  for (const [name, value] of Object.entries(globals)) vi.stubGlobal(name, value);
  return doc;
}
