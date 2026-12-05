import { afterEach, describe, expect, it, vi } from "vitest";
import { clampTop, peekFromMenu, peekName, rowPeek, usePeek } from "./usePeek";
import { mountHook } from "../../test/hooks";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

describe("usePeek helpers", () => {
  const el = { getBoundingClientRect: () => ({ right: 200, top: 100 }) } as HTMLElement;
  it("opens from the row's Space or its menu's Peek item, beside the row, and reads its rows", async () => {
    vi.stubGlobal("window", { innerHeight: 800 });
    const read = vi.fn().mockResolvedValue(["last terminal row"]);
    const h = mountHook(() => usePeek(read));
    h.current.open("tab-a", el); h.flush();
    expect(h.current.state).toMatchObject({ id: "tab-a", at: { x: 208, y: 100 } });
    expect(read).toHaveBeenCalledExactlyOnceWith("tab-a");
    await Promise.resolve(); h.flush();
    expect(h.current.state?.rows).toEqual(["last terminal row"]);
    h.current.close(); h.flush();
    expect(h.current.state).toBeNull();
    h.unmount();
  });
  it("hover_opens_nothing: the hook has no hover to open on, and no timer that would", () => {
    vi.useFakeTimers();
    vi.stubGlobal("window", { innerHeight: 800 });
    const read = vi.fn().mockResolvedValue([]);
    const h = mountHook(() => usePeek(read));
    expect(Object.keys(h.current).sort()).toEqual(["close", "open", "state"]);
    vi.advanceTimersByTime(1000); h.flush();
    expect(h.current.state).toBeNull();
    expect(read).not.toHaveBeenCalled();
    expect(vi.getTimerCount()).toBe(0);
    h.unmount();
  });
  it("peekFromMenu focuses the row before it opens, so focus is never left on the page while the read runs", () => {
    const calls: string[] = [];
    const rowEl = { focus: () => calls.push("focus") } as unknown as HTMLElement;
    peekFromMenu(rowEl, true, () => calls.push("open"));
    expect(calls).toEqual(["focus", "open"]);
  });
  it("peekFromMenu leaves focus on the row when there is no reader, and does nothing without a row", () => {
    const calls: string[] = [];
    const rowEl = { focus: () => calls.push("focus") } as unknown as HTMLElement;
    peekFromMenu(rowEl, false, () => calls.push("open"));
    expect(calls).toEqual(["focus"]);
    expect(() => peekFromMenu(null, true, () => calls.push("open"))).not.toThrow();
    expect(calls).toEqual(["focus"]);
  });
  it("rowPeek gives a row its Space handler only where Peek can read it: Space on any other row does nothing, as the menu has no item", () => {
    const open = vi.fn();
    const el = {} as HTMLElement;
    const read = vi.fn();
    expect(rowPeek(read, () => true, "a", open)).toBeDefined();
    rowPeek(read, () => true, "a", open)!.onOpen(el);
    expect(open).toHaveBeenCalledExactlyOnceWith("a", el);
    expect(rowPeek(read, (id) => id !== "ended", "ended", open)).toBeUndefined();
    expect(rowPeek(undefined, () => true, "a", open)).toBeUndefined();
    expect(rowPeek(read, undefined, "a", open)).toBeDefined();
  });
  it("names the dialog by project and name", () => {
    expect(peekName({ project: "billing", name: "api" })).toBe("Peek: billing · api");
    expect(peekName({ project: "", name: "api" })).toBe("Peek: api");
  });
  it("keeps the popover inside the window", () => {
    expect(clampTop(100, 800, 300)).toBe(100);
    expect(clampTop(700, 800, 300)).toBe(492);
    expect(clampTop(10, 200, 300)).toBe(8);
  });
});
