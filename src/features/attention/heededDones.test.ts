import { afterEach, describe, expect, it, vi } from "vitest";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import { useHeededDones } from "./heededDones";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));
const browser = vi.hoisted(() => ({ page: false }));
vi.mock("../browser/pageStore", () => ({ focusedPage: () => (browser.page ? "page" : null), subscribePages: () => () => {} }));
vi.mock("../browser/pageFocus", async () => ({ windowFocused: (doc: { hasFocus(): boolean } = document) => doc.hasFocus() || browser.page }));
afterEach(() => { vi.unstubAllGlobals(); browser.page = false; });

const row = (status: GlyphKind, extra: Partial<RowModel> = {}): RowModel => ({
  id: "one", name: "Session", project: "stackade", projectKey: "stackade",
  agent: "claude", status, phrase: "", finished: 1, ...extra,
});

/** A window the test can put in front or behind, telling its listeners as the real one does. */
function stubWindow(focused = true) {
  const state = { focused, visibility: "visible" };
  const listeners = new Map<string, Set<() => void>>();
  const on = (type: string, fn: () => void) => { (listeners.get(type) ?? listeners.set(type, new Set()).get(type)!).add(fn); };
  const off = (type: string, fn: () => void) => { listeners.get(type)?.delete(fn); };
  vi.stubGlobal("window", { addEventListener: on, removeEventListener: off });
  vi.stubGlobal("document", { hasFocus: () => state.focused, get visibilityState() { return state.visibility; }, addEventListener: on, removeEventListener: off });
  const tell = (type: string) => listeners.get(type)?.forEach((fn) => fn());
  return {
    focus() { state.focused = true; tell("focus"); },
    blur() { state.focused = false; tell("blur"); },
    /** Shown again or hidden with no focus event, as from the tray. */
    visibility(v: string) { state.visibility = v; tell("visibilitychange"); },
  };
}

function mount(first: RowModel[], selected: string | undefined) {
  let rows = first;
  let id = selected;
  const h = mountHook(() => useHeededDones(rows, id));
  return {
    heeded: () => h.flush().map((r) => r.heeded === true),
    next(list: RowModel[], select: string | undefined = id) {
      rows = list;
      id = select;
      h.rerender();
      return h.flush().map((r) => r.heeded === true);
    },
    unmount: h.unmount,
  };
}

// The owner's rule of 2027-01-01 (#801): selecting the tab, with StackADE in front, ends the pulse of its Done.
describe("useHeededDones: an unseen Done the person has clicked", () => {
  const two = (status: GlyphKind, extra: Partial<RowModel> = {}) => [row(status, extra), row("idle", { id: "two" })];

  it("flags the Done of the selected tab, in the render that shows it, and keeps it flagged when another is selected", () => {
    stubWindow();
    const h = mount(two("done-unseen"), "two");
    expect(h.heeded()).toEqual([false, false]);
    expect(h.next(two("done-unseen"), "one")).toEqual([true, false]);
    expect(h.next(two("done-unseen"), "two")).toEqual([true, false]);
    h.unmount();
  });

  it("does not flag a Done while StackADE is behind, and flags it when the window comes to the front", () => {
    const window = stubWindow(false);
    const h = mount(two("done-unseen"), "one");
    expect(h.heeded()).toEqual([false, false]);
    window.focus();
    expect(h.heeded()).toEqual([true, false]);
    // The click was made: going behind again does not start the same Done again.
    window.blur();
    expect(h.heeded()).toEqual([true, false]);
    h.unmount();
  });

  it("counts a hidden window as behind, though it saw no blur", () => {
    const window = stubWindow();
    window.visibility("hidden");
    const h = mount(two("done-unseen"), "one");
    expect(h.heeded()).toEqual([false, false]);
    window.visibility("visible");
    expect(h.heeded()).toEqual([true, false]);
    h.unmount();
  });

  it("counts a browser page with the keyboard as the window in front", () => {
    browser.page = true;
    stubWindow(false);
    const h = mount(two("done-unseen"), "one");
    expect(h.heeded()).toEqual([true, false]);
    h.unmount();
  });

  it("flags a turn that finishes while its tab is selected and in front", () => {
    stubWindow();
    const h = mount(two("working", { finished: 1 }), "one");
    expect(h.next(two("done-unseen", { finished: 2 }))).toEqual([true, false]);
    h.unmount();
  });

  it("starts over for the next Done: a turn that finished more is news", () => {
    stubWindow();
    const h = mount(two("done-unseen"), "one");
    expect(h.next(two("done-unseen"), "two")).toEqual([true, false]);
    expect(h.next(two("done-unseen", { finished: 2 }))).toEqual([false, false]);
    h.unmount();
  });

  it("stays flagged after a wait that finished no turn", () => {
    stubWindow();
    const h = mount(two("done-unseen"), "one");
    expect(h.next(two("needs-question"), "two")).toEqual([false, false]);
    expect(h.next(two("done-unseen"))).toEqual([true, false]);
    h.unmount();
  });

  it("returns the rows it was given while no Done is flagged", () => {
    stubWindow();
    const rows = two("working");
    const h = mountHook(() => useHeededDones(rows, "one"));
    expect(h.current).toBe(rows);
    h.unmount();
  });
});
