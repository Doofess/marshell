import { afterEach, beforeEach, expect, it, vi } from "vitest";
import type { Endpoint } from "../../generated/Endpoint";
import type { ViewReport } from "../../lib/api/ui";
import { mountHook } from "../../test/hooks";
import { dispatchPage } from "../browser/pageStore";
import type { OnScreenFacts } from "./onScreen";
import { useViewReport } from "./useViewReport";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

const endpoints = new Map<number, Endpoint>();
/** One object per port, as the app holds its endpoint: a new object is a restarted core. */
const ep = (port: number) => endpoints.get(port) ?? endpoints.set(port, { port, token: "t", platform: "windows" } as Endpoint).get(port)!;
let win: EventTarget;
let focused: boolean;
const send = vi.fn(async (_ep: Endpoint, _report: ViewReport) => {});

/** The window shows terminal `tab` in the main area, at its last line, and nothing else. */
const showing = (tab: string | null): Omit<OnScreenFacts, "windowFocused"> => ({
  mainView: "sessions",
  layers: [],
  paneMode: "hidden",
  selected: tab,
  selectedAtLastLine: tab === null ? null : true,
  panel: null,
  panelAtLastLine: null,
});
const report = (tab: string, window_focused = true): ViewReport => ({ window_focused, visible_tabs: [tab], main_tab: tab, selected_tab: tab });
/** Terminal `tab` is selected under a side pane that covers the main area: an expanded panel, or one open in a narrow window. */
const covered = (tab: string | null): Omit<OnScreenFacts, "windowFocused"> => ({ ...showing(tab), paneMode: "cover" });

beforeEach(() => {
  vi.useFakeTimers();
  win = new EventTarget();
  focused = true;
  vi.stubGlobal("window", win);
  vi.stubGlobal("document", { hasFocus: () => focused });
  send.mockClear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

it("reports once on mount, with the main area's terminal named", () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  h.unmount();
});

it("reports a blur and a focus, at most once per 200 ms", async () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  send.mockClear();
  focused = false;
  win.dispatchEvent(new Event("blur"));
  expect(send).not.toHaveBeenCalled();
  focused = true;
  win.dispatchEvent(new Event("focus"));
  focused = false;
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a", false));
  h.unmount();
});

it("reports a change in what is on screen", async () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await vi.advanceTimersByTimeAsync(250);
  send.mockClear();
  facts = { ...showing("a"), selectedAtLastLine: false };
  h.rerender();
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), { window_focused: true, visible_tabs: [], main_tab: "a", selected_tab: "a" });
  h.unmount();
});

it("sends a change of the main-area terminal at once, even inside the 200 ms gap", async () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await settle();
  send.mockClear();
  facts = showing("b");
  h.rerender();
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("b"));
  h.unmount();
});

it("sends a quick switch away and back, A to B to A, so the core hears the B in between", async () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await settle();
  send.mockClear();
  facts = showing("b");
  h.rerender();
  facts = showing("a");
  h.rerender();
  await settle();
  expect(send.mock.calls.map((c) => c[1].main_tab)).toEqual(["b", "a"]);
  h.unmount();
});

it("sends the main area going to nothing (History, a covering view) and coming back", async () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await settle();
  send.mockClear();
  facts = { ...showing("a"), mainView: "history" };
  h.rerender();
  facts = showing("a");
  h.rerender();
  await settle();
  expect(send.mock.calls.map((c) => c[1].main_tab)).toEqual([null, "a"]);
  h.unmount();
});

it("sends another tab picked under a covering side pane, though the main area names none before and after", async () => {
  let facts = covered("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await vi.advanceTimersByTimeAsync(250);
  send.mockClear();
  facts = covered("b");
  h.rerender();
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), { window_focused: true, visible_tabs: [], main_tab: null, selected_tab: "b" });
  h.unmount();
});

it("sends every tab of a quick pick under a cover, in order: selecting each ends what it said of its command", async () => {
  const g = gated();
  let facts = covered(null);
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  for (const tab of ["b", "c", "b"]) {
    facts = covered(tab);
    h.rerender();
  }
  // All of it inside the 200 ms gap.
  for (let i = 0; i < 4; i++) {
    g.calls[i]?.resolve();
    await settle();
  }
  expect(g.calls.map((c) => c.report.selected_tab)).toEqual([undefined, "b", "c", "b"]);
  h.unmount();
});

it("retries a failed pick under a cover once, ahead of the next one", async () => {
  const g = gated();
  let facts = covered("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = covered("b");
  h.rerender();
  facts = covered("c");
  h.rerender();
  g.calls[1]?.reject();
  await settle();
  g.calls[2]?.resolve();
  await settle();
  expect(g.calls.map((c) => c.report.selected_tab)).toEqual(["a", "b", "b", "c"]);
  h.unmount();
});

it("still holds back a change that is not the main terminal's", async () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  await vi.advanceTimersByTimeAsync(250);
  facts = { ...showing("a"), selectedAtLastLine: false };
  h.rerender();
  send.mockClear();
  facts = showing("a");
  h.rerender();
  expect(send).not.toHaveBeenCalled();
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  h.unmount();
});

it("never sends the same value twice, on a blur that changes nothing", async () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  await vi.advanceTimersByTimeAsync(250);
  send.mockClear();
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(250);
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(250);
  expect(send).not.toHaveBeenCalled();
  h.unmount();
});

it("sends the current report on every focus gain, even one equal to the last sent (the window shown again from the tray)", async () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  await vi.advanceTimersByTimeAsync(250);
  send.mockClear();
  win.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  win.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledTimes(2);
  h.unmount();
});

it("sends a focus gain once only, though a send is in flight and the gap has not passed", async () => {
  const g = gated();
  const h = mountHook(() => useViewReport(ep(1), showing("a"), g.fn));
  g.calls[0]?.resolve();
  await settle();
  win.dispatchEvent(new Event("focus"));
  win.dispatchEvent(new Event("focus"));
  expect(g.calls).toHaveLength(1);
  await vi.advanceTimersByTimeAsync(250);
  expect(g.calls).toHaveLength(2);
  g.calls[1]?.resolve();
  await vi.advanceTimersByTimeAsync(500);
  expect(g.calls).toHaveLength(2);
  h.unmount();
});

it("sends again after a core restart, which hands over a new endpoint", async () => {
  let endpoint = ep(1);
  const h = mountHook(() => useViewReport(endpoint, showing("a"), send));
  await vi.advanceTimersByTimeAsync(250);
  send.mockClear();
  endpoint = ep(2);
  h.rerender();
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(2), report("a"));
  h.unmount();
});

it("sends nothing without an endpoint and nothing after unmount", async () => {
  mountHook(() => useViewReport(undefined, showing("a"), send)).unmount();
  expect(send).not.toHaveBeenCalled();
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  send.mockClear();
  h.unmount();
  focused = false;
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(500);
  expect(send).not.toHaveBeenCalled();
});

/** A `send` whose promises the test settles by hand, like requests that are still on the wire. */
const gated = () => {
  const calls: { report: ViewReport; resolve: () => void; reject: () => void }[] = [];
  const fn = vi.fn(
    (_ep: Endpoint, r: ViewReport) => new Promise<void>((resolve, reject) => calls.push({ report: r, resolve, reject: () => reject(new Error("down")) })),
  );
  return { fn, calls, mains: () => calls.map((c) => c.report.main_tab) };
};
const settle = () => vi.advanceTimersByTimeAsync(0);

it("starts no send before the one in flight has settled, so the core hears the main areas in order", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  facts = showing("b");
  h.rerender();
  facts = showing("c");
  h.rerender();
  expect(g.mains()).toEqual(["a"]);
  g.calls[0]?.resolve();
  await settle();
  expect(g.mains()).toEqual(["a", "b"]);
  g.calls[1]?.resolve();
  await settle();
  expect(g.mains()).toEqual(["a", "b", "c"]);
  h.unmount();
});

it("still delivers the B of a quick A, B, A while the first send is in flight, before the second A", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = showing("b");
  h.rerender();
  facts = showing("a");
  h.rerender();
  expect(g.mains()).toEqual(["a", "b"]);
  g.calls[1]?.resolve();
  await settle();
  expect(g.mains()).toEqual(["a", "b", "a"]);
  h.unmount();
});

it("coalesces changes that are not the main terminal's into the latest while a send is in flight, after the 200 ms gap", async () => {
  const g = gated();
  const h = mountHook(() => useViewReport(ep(1), showing("a"), g.fn));
  focused = false;
  win.dispatchEvent(new Event("blur"));
  focused = true;
  win.dispatchEvent(new Event("focus"));
  focused = false;
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(500);
  expect(g.calls).toHaveLength(1);
  g.calls[0]?.resolve();
  await settle();
  expect(g.calls.map((c) => c.report.window_focused)).toEqual([true, false]);
  h.unmount();
});

it("folds a change that is not the main terminal's into the main-area report queued behind the one in flight", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  facts = showing("b");
  h.rerender();
  facts = { ...showing("b"), selectedAtLastLine: false };
  h.rerender();
  g.calls[0]?.resolve();
  await settle();
  expect(g.calls.map((c) => c.report)).toEqual([report("a"), { window_focused: true, visible_tabs: [], main_tab: "b", selected_tab: "b" }]);
  h.unmount();
});

it("goes on to the queued report after a send fails, and forgets the failed value", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  facts = showing("b");
  h.rerender();
  g.calls[0]?.reject();
  await settle();
  expect(g.mains()).toEqual(["a", "b"]);
  g.calls[1]?.resolve();
  await settle();
  facts = showing("a");
  h.rerender();
  expect(g.mains()).toEqual(["a", "b", "a"]);
  h.unmount();
});

it("forgets a failed value, so a report equal to it is sent again", async () => {
  const g = gated();
  const h = mountHook(() => useViewReport(ep(1), showing("a"), g.fn));
  g.calls[0]?.reject();
  await settle();
  // A blur that changes nothing is dropped as a repeat, unless the failed `a` was forgotten.
  win.dispatchEvent(new Event("blur"));
  await vi.advanceTimersByTimeAsync(250);
  expect(g.mains()).toEqual(["a", "a"]);
  g.calls[1]?.resolve();
  await settle();
  win.dispatchEvent(new Event("focus"));
  await vi.advanceTimersByTimeAsync(250);
  expect(g.mains()).toEqual(["a", "a", "a"]);
  h.unmount();
});

it("retries a failed main-area change once, so the core hears the B of a quick A, B, A though the B failed", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = showing("b");
  h.rerender();
  facts = showing("a");
  h.rerender();
  g.calls[1]?.reject();
  await settle();
  expect(g.mains()).toEqual(["a", "b", "b"]);
  g.calls[2]?.resolve();
  await settle();
  expect(g.mains()).toEqual(["a", "b", "b", "a"]);
  h.unmount();
});

it("gives up on a main-area change after one retry, so a dead core is not spun on", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = showing("b");
  h.rerender();
  facts = showing("a");
  h.rerender();
  g.calls[1]?.reject();
  await settle();
  g.calls[2]?.reject();
  await settle();
  expect(g.mains()).toEqual(["a", "b", "b", "a"]);
  g.calls[3]?.reject();
  await vi.advanceTimersByTimeAsync(1000);
  expect(g.mains()).toEqual(["a", "b", "b", "a", "a"]);
  g.calls[4]?.reject();
  await vi.advanceTimersByTimeAsync(1000);
  expect(g.mains()).toEqual(["a", "b", "b", "a", "a"]);
  h.unmount();
});

it("does not retry a failed report that left the main area alone", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = { ...showing("a"), selectedAtLastLine: false };
  h.rerender();
  await vi.advanceTimersByTimeAsync(250);
  expect(g.calls).toHaveLength(2);
  g.calls[1]?.reject();
  await vi.advanceTimersByTimeAsync(1000);
  expect(g.calls).toHaveLength(2);
  h.unmount();
});

it("sends no retry after unmount", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  g.calls[0]?.resolve();
  await settle();
  facts = showing("b");
  h.rerender();
  h.unmount();
  g.calls[1]?.reject();
  await vi.advanceTimersByTimeAsync(500);
  expect(g.mains()).toEqual(["a", "b"]);
});

it("sends nothing more after unmount, though a send was in flight and a report queued", async () => {
  const g = gated();
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, g.fn));
  facts = showing("b");
  h.rerender();
  h.unmount();
  g.calls[0]?.resolve();
  await vi.advanceTimersByTimeAsync(500);
  expect(g.mains()).toEqual(["a"]);
});

it("reports the window as focused while a page has the keyboard, though the document says it has no focus", async () => {
  focused = false;
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  await vi.advanceTimersByTimeAsync(250);
  dispatchPage({ type: "opening", key: "s/p" });
  send.mockClear();
  dispatchPage({ type: "focus", key: "s/p", focused: true });
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  dispatchPage({ type: "focus", key: "s/p", focused: false });
  await vi.advanceTimersByTimeAsync(250);
  expect(send).toHaveBeenLastCalledWith(ep(1), report("a", false));
  h.unmount();
});
