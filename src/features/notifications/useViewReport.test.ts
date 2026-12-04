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
const report = (tab: string, window_focused = true): ViewReport => ({ window_focused, visible_tabs: [tab], main_tab: tab });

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

it("reports a blur and a focus, at most once per 200 ms", () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  send.mockClear();
  focused = false;
  win.dispatchEvent(new Event("blur"));
  expect(send).not.toHaveBeenCalled();
  focused = true;
  win.dispatchEvent(new Event("focus"));
  focused = false;
  win.dispatchEvent(new Event("blur"));
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a", false));
  h.unmount();
});

it("reports a change in what is on screen", () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  vi.advanceTimersByTime(250);
  send.mockClear();
  facts = { ...showing("a"), selectedAtLastLine: false };
  h.rerender();
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), { window_focused: true, visible_tabs: [], main_tab: "a" });
  h.unmount();
});

it("sends a change of the main-area terminal at once, even inside the 200 ms gap", () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  send.mockClear();
  facts = showing("b");
  h.rerender();
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("b"));
  h.unmount();
});

it("sends a quick switch away and back, A to B to A, so the core hears the B in between", () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  send.mockClear();
  facts = showing("b");
  h.rerender();
  facts = showing("a");
  h.rerender();
  expect(send.mock.calls.map((c) => c[1].main_tab)).toEqual(["b", "a"]);
  h.unmount();
});

it("sends the main area going to nothing (History, a covering view) and coming back", () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  send.mockClear();
  facts = { ...showing("a"), mainView: "history" };
  h.rerender();
  facts = showing("a");
  h.rerender();
  expect(send.mock.calls.map((c) => c[1].main_tab)).toEqual([null, "a"]);
  h.unmount();
});

it("still holds back a change that is not the main terminal's", () => {
  let facts = showing("a");
  const h = mountHook(() => useViewReport(ep(1), facts, send));
  vi.advanceTimersByTime(250);
  facts = { ...showing("a"), selectedAtLastLine: false };
  h.rerender();
  send.mockClear();
  facts = showing("a");
  h.rerender();
  expect(send).not.toHaveBeenCalled();
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  h.unmount();
});

it("never sends the same value twice", () => {
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  vi.advanceTimersByTime(250);
  send.mockClear();
  win.dispatchEvent(new Event("focus"));
  vi.advanceTimersByTime(250);
  win.dispatchEvent(new Event("blur"));
  vi.advanceTimersByTime(250);
  expect(send).not.toHaveBeenCalled();
  h.unmount();
});

it("sends again after a core restart, which hands over a new endpoint", () => {
  let endpoint = ep(1);
  const h = mountHook(() => useViewReport(endpoint, showing("a"), send));
  vi.advanceTimersByTime(250);
  send.mockClear();
  endpoint = ep(2);
  h.rerender();
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(2), report("a"));
  h.unmount();
});

it("sends nothing without an endpoint and nothing after unmount", () => {
  mountHook(() => useViewReport(undefined, showing("a"), send)).unmount();
  expect(send).not.toHaveBeenCalled();
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  send.mockClear();
  h.unmount();
  focused = false;
  win.dispatchEvent(new Event("blur"));
  vi.advanceTimersByTime(500);
  expect(send).not.toHaveBeenCalled();
});

it("reports the window as focused while a page has the keyboard, though the document says it has no focus", () => {
  focused = false;
  const h = mountHook(() => useViewReport(ep(1), showing("a"), send));
  vi.advanceTimersByTime(250);
  dispatchPage({ type: "opening", key: "s/p" });
  send.mockClear();
  dispatchPage({ type: "focus", key: "s/p", focused: true });
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenCalledExactlyOnceWith(ep(1), report("a"));
  dispatchPage({ type: "focus", key: "s/p", focused: false });
  vi.advanceTimersByTime(250);
  expect(send).toHaveBeenLastCalledWith(ep(1), report("a", false));
  h.unmount();
});
