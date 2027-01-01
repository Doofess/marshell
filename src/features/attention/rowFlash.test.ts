import { afterEach, describe, expect, it, vi } from "vitest";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import { attentionFlashes, useRowFlash } from "./rowFlash";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));
afterEach(() => { vi.useRealTimers(); vi.unstubAllGlobals(); });

const row = (status: GlyphKind, extra: Partial<RowModel> = {}): RowModel => ({
  id: "one", name: "Session", project: "stackade", projectKey: "stackade",
  agent: "claude", status, phrase: "", ...extra,
});

describe("attentionFlashes", () => {
  it("does not flash the first snapshot", () => {
    expect(attentionFlashes(null, [row("error")])).toEqual([]);
  });
  // A turn ending while the terminal is seen is done-seen: it flashes once, as an error does.
  it.each<GlyphKind>(["done-seen", "error"])("flashes working → %s", (status) => {
    expect(attentionFlashes(new Map([["one", "working"]]), [row(status)])).toEqual(["one"]);
  });
  // #801: a wait pulses for as long as it lasts, and a Done nobody has seen until they select it, which takes the place of the
  // one flash. A shell command's end (#800) is a wait here too.
  it.each<GlyphKind>(["needs-permission", "needs-question", "done-unseen"])("does not flash working → %s", (status) => {
    expect(attentionFlashes(new Map([["one", "working"]]), [row(status)])).toEqual([]);
  });
  // A turn that ends in a terminal selected, in front and scrolled up is unseen but clicked: nothing pulses, so it flashes.
  it("flashes working → an unread Done the person has already clicked, and not the click itself", () => {
    const clicked = row("done-unseen", { heeded: true, finished: 2 });
    expect(attentionFlashes(new Map([["one", "working"]]), [clicked], new Map([["one", 1]]))).toEqual(["one"]);
    expect(attentionFlashes(new Map([["one", "done-unseen"]]), [clicked], new Map([["one", 2]]))).toEqual([]);
    expect(attentionFlashes(new Map([["one", "done-seen"]]), [clicked], new Map([["one", 1]]))).toEqual(["one"]);
  });
  it.each<[GlyphKind, GlyphKind]>([
    ["working", "idle"], ["idle", "working"], ["needs-permission", "needs-permission"], ["done-unseen", "done-seen"],
    // Mark unread turns a read check into an unread one with no turn finishing: a mark, not news.
    ["done-seen", "done-unseen"],
  ])("does not flash %s → %s", (from, to) => {
    expect(attentionFlashes(new Map([["one", from]]), [row(to)])).toEqual([]);
  });
  // The sessions stream keeps only the latest value: a cycle that ran seen can leave an unread check turning into a read one.
  it("flashes done-unseen → done-seen when a cycle finished in between (finished went up)", () => {
    expect(attentionFlashes(new Map([["one", "done-unseen"]]), [row("done-seen", { finished: 3 })], new Map([["one", 2]]))).toEqual(["one"]);
  });
  it.each<[GlyphKind, GlyphKind]>([["done-seen", "done-unseen"], ["done-unseen", "done-seen"]])("does not flash %s → %s when finished stayed the same", (from, to) => {
    expect(attentionFlashes(new Map([["one", from]]), [row(to, { finished: 2 })], new Map([["one", 2]]))).toEqual([]);
  });
  it("flashes a read Done that finished another cycle and kept its check", () => {
    expect(attentionFlashes(new Map([["one", "done-seen"]]), [row("done-seen", { finished: 3 })], new Map([["one", 2]]))).toEqual(["one"]);
  });
  // One that ran off screen pulses instead, whatever the row read before.
  it.each<GlyphKind>(["done-seen", "done-unseen"])("does not flash %s → done-unseen with a cycle finished in between", (from) => {
    expect(attentionFlashes(new Map([["one", from]]), [row("done-unseen", { finished: 3 })], new Map([["one", 2]]))).toEqual([]);
  });
  it("skips a muted row entering error", () => {
    expect(attentionFlashes(new Map([["one", "working"]]), [row("error", { muted: true })])).toEqual([]);
  });
  it("skips a new row", () => {
    expect(attentionFlashes(new Map([["other", "working"]]), [row("error")])).toEqual([]);
  });
  it("does not flash ten rows restored together", () => {
    const rows = Array.from({ length: 10 }, (_, i) => row("error", { id: String(i) }));
    expect(attentionFlashes(new Map(), rows)).toEqual([]);
  });
});

function frames() {
  vi.useFakeTimers();
  vi.stubGlobal("requestAnimationFrame", (callback: FrameRequestCallback) => setTimeout(() => callback(performance.now()), 16));
  vi.stubGlobal("cancelAnimationFrame", (id: ReturnType<typeof setTimeout>) => clearTimeout(id));
}

describe("useRowFlash", () => {
  it("clears a flash after 600 ms without changing the input rows", () => {
    frames();
    let rows = [row("working")];
    const h = mountHook(() => useRowFlash(rows));
    expect(h.current[0]!.flash).toBeFalsy();
    rows = [row("error")];
    h.rerender();
    expect(h.current[0]!.flash).toBe(true);
    expect(rows[0]!.flash).toBeUndefined();
    vi.advanceTimersByTime(599);
    expect(h.flush()[0]!.flash).toBe(true);
    vi.advanceTimersByTime(1);
    expect(h.flush()[0]!.flash).toBeFalsy();
    h.unmount();
  });

  it("flashes a read Done that finished again while seen, and not one that was only marked unread", () => {
    frames();
    let rows = [row("done-seen", { finished: 1 })];
    const h = mountHook(() => useRowFlash(rows));
    rows = [row("done-seen", { finished: 2 })];
    h.rerender();
    expect(h.current[0]!.flash).toBe(true);
    vi.advanceTimersByTime(600);
    rows = [row("done-unseen", { finished: 2, marked: true })];
    expect(h.rerender()[0]!.flash).toBeFalsy();
    h.unmount();
  });

  it("restarts a flash next frame when a row finishes again within 600 ms", () => {
    frames();
    let rows = [row("working")];
    const h = mountHook(() => useRowFlash(rows));
    rows = [row("done-seen")];
    h.rerender();
    vi.advanceTimersByTime(200);
    rows = [row("working")];
    h.rerender();
    rows = [row("error")];
    expect(h.rerender()[0]!.flash).toBeFalsy();
    vi.advanceTimersByTime(16);
    expect(h.flush()[0]!.flash).toBe(true);
    vi.advanceTimersByTime(384);
    expect(h.flush()[0]!.flash).toBe(true);
    vi.advanceTimersByTime(215);
    expect(h.flush()[0]!.flash).toBe(true);
    vi.advanceTimersByTime(1);
    expect(h.flush()[0]!.flash).toBeFalsy();
    h.unmount();
  });

  // #801: the flash is a 24% tint (held under reduced motion), and a calling row never passes 12%.
  it.each<GlyphKind>(["needs-permission", "needs-question", "done-unseen"])("drops a flash still running when the row turns %s", (status) => {
    frames();
    let rows = [row("working")];
    const h = mountHook(() => useRowFlash(rows));
    rows = [row("done-seen")];
    h.rerender();
    expect(h.current[0]!.flash).toBe(true);
    rows = [row(status)];
    expect(h.rerender()[0]!.flash).toBeFalsy();
    h.unmount();
  });

  it("keeps independent expiry times through unrelated snapshots", () => {
    frames();
    let rows = [row("working"), row("working", { id: "two" })];
    const h = mountHook(() => useRowFlash(rows));
    rows = [row("error"), row("working", { id: "two" })];
    h.rerender();
    vi.advanceTimersByTime(200);
    rows = [row("error"), row("done-seen", { id: "two" })];
    h.rerender();
    vi.advanceTimersByTime(400);
    expect(h.flush().map((r) => !!r.flash)).toEqual([false, true]);
    vi.advanceTimersByTime(200);
    expect(h.flush().map((r) => !!r.flash)).toEqual([false, false]);
    h.unmount();
  });

  it("cancels pending frames and timers on unmount", () => {
    frames();
    let rows = [row("working"), row("working", { id: "two" })];
    const h = mountHook(() => useRowFlash(rows));
    rows = [row("error"), row("error", { id: "two" })];
    h.rerender();
    rows = [row("done-seen"), row("error", { id: "two" })];
    h.rerender();
    h.unmount();
    expect(vi.getTimerCount()).toBe(0);
  });
});
