import { useEffect, useState } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import { mountHook } from "../../test/hooks";
import type { Layer } from "../notifications/onScreen";
import type { PaneMode } from "../window/paneLayout";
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

/** What the window draws, as far as the hook reads it. */
type Drawn = { mainView: "sessions" | "history"; layers: Layer[]; paneMode: PaneMode };
const TERMINAL: Drawn = { mainView: "sessions", layers: [], paneMode: "hidden" };

/**
 * `coversAt` says which tabs have an expanded pane. As in the window, the pane's mode is told by an effect, so it reaches
 * the hook one render after what set it.
 */
function mount(first: RowModel[], selected: string | undefined, coversAt: (id: string | undefined, drawn: Drawn) => PaneMode = (_, drawn) => drawn.paneMode) {
  let rows = first;
  let id = selected;
  let drawn = TERMINAL;
  let pane = "pane";
  const h = mountHook(() => {
    const [paneMode, setPaneMode] = useState<PaneMode>("hidden");
    const mode = coversAt(id, drawn);
    useEffect(() => setPaneMode(mode), [mode]);
    return useHeededDones(rows, { ...drawn, paneMode, selected: id ?? null }, pane);
  });
  const read = () => h.flush().map((r) => r.heeded === true);
  return {
    heeded: read,
    next(list: RowModel[], select: string | undefined = id) {
      rows = list;
      id = select;
      h.rerender();
      return read();
    },
    /** The rows and what of the pane changed, in one render. */
    arrive(list: RowModel[], nextPane: string) {
      rows = list;
      pane = nextPane;
      h.rerender();
      return read();
    },
    draw(next: Partial<Drawn>) {
      drawn = { ...TERMINAL, ...next };
      h.rerender();
      return read();
    },
    unmount: h.unmount,
  };
}

// The owner's rule of 2027-01-01 (#801): selecting the tab, with StackADE in front, ends the pulse of its Done.
describe("useHeededDones: an unread Done the person has clicked", () => {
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

  // The core counts from nothing again after Resume: a Done that reaches the old number was never clicked.
  it.each([[undefined], [1]])("forgets the click once the count falls (to %s), so the same number later calls again", (fallen) => {
    stubWindow();
    const h = mount(two("done-unseen", { finished: 2 }), "one");
    expect(h.next(two("idle", { finished: fallen }), "two")).toEqual([false, false]);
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
    const h = mountHook(() => useHeededDones(rows, { ...TERMINAL, selected: "one" }, "pane"));
    expect(h.current).toBe(rows);
    h.unmount();
  });

  // The lead's ruling from "until you click it": behind a cover the person hasn't looked at it.
  it.each<[string, Partial<Drawn>]>([
    ["Settings", { layers: ["settings"] }],
    ["the Departures board", { layers: ["departures"] }],
    ["the Review sheet", { layers: ["review"] }],
    ["History", { mainView: "history" }],
    ["a side pane over the terminal", { paneMode: "cover" }],
  ])("does not flag a Done under %s, and flags it once the terminal shows again", (_, cover) => {
    stubWindow();
    const h = mount(two("working"), "one");
    h.draw(cover);
    expect(h.next(two("done-unseen", { finished: 2 }))).toEqual([false, false]);
    expect(h.draw({})).toEqual([true, false]);
    h.unmount();
  });

  it("waits for the window too when the cover goes while StackADE is behind", () => {
    const window = stubWindow();
    const h = mount(two("working"), "one");
    h.draw({ layers: ["settings"] });
    h.next(two("done-unseen", { finished: 2 }));
    window.blur();
    expect(h.draw({})).toEqual([false, false]);
    window.focus();
    expect(h.heeded()).toEqual([true, false]);
    h.unmount();
  });

  it("flags a Done under what leaves the terminal drawn: the palette, a dialog, a pane beside it", () => {
    stubWindow();
    const h = mount(two("working"), "one");
    h.draw({ layers: ["palette", "dialog"], paneMode: "beside" });
    expect(h.next(two("done-unseen", { finished: 2 }))).toEqual([true, false]);
    h.unmount();
  });

  // The pane's mode is a render late: neither a tab whose pane is expanded nor History closing over a pane that covers
  // may count in the render before the mode arrives.
  it("does not flag the Done of a tab that is selected under its own expanded pane", () => {
    stubWindow();
    const h = mount(two("done-unseen"), "two", (id) => (id === "one" ? "cover" : "beside"));
    expect(h.next(two("done-unseen"), "one")).toEqual([false, false]);
    h.unmount();
  });

  // The window is drawn only once the sessions have loaded, so no mode has been told before the first rows.
  it("does not flag a Done that arrives with the window, whose saved pane covers the terminal", () => {
    stubWindow();
    let drawnYet = false;
    const h = mount([], "one", () => (drawnYet ? "cover" : "hidden"));
    drawnYet = true;
    expect(h.arrive(two("done-unseen"), "drawn")).toEqual([false, false]);
    h.unmount();
  });

  it("does not flag a Done when History closes onto a pane that covers the terminal", () => {
    stubWindow();
    // History hides the pane, and closing it brings the pane back over the terminal.
    const h = mount(two("working"), "one", (_, drawn) => (drawn.mainView === "history" ? "hidden" : "cover"));
    h.draw({ mainView: "history" });
    h.next(two("done-unseen", { finished: 2 }));
    expect(h.draw({})).toEqual([false, false]);
    h.unmount();
  });
});
