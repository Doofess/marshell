import { describe, expect, it, vi } from "vitest";
import type { GlyphKind } from "../../components/StatusGlyph/glyphs";
import { mountHook } from "../../test/hooks";
import type { RowModel } from "../sidebar/types";
import { useMarkedRows } from "./markedRows";

vi.mock("react", async () => ({ ...await vi.importActual("react"), ...(await import("../../test/hooks")).hooks }));

const row = (status: GlyphKind, extra: Partial<RowModel> = {}): RowModel => ({
  id: "one", name: "Session", project: "stackade", projectKey: "stackade",
  agent: "claude", status, phrase: "", ...extra,
});

/** Feeds the hook one list after another, as the core's updates do, and returns whether each step's first row is marked. */
function run(...steps: RowModel[][]): (boolean | undefined)[] {
  let rows = steps[0]!;
  const h = mountHook(() => useMarkedRows(rows));
  const out = [h.current[0]!.marked];
  for (const next of steps.slice(1)) {
    rows = next;
    out.push(h.rerender()[0]!.marked);
  }
  h.unmount();
  return out;
}

describe("useMarkedRows: a check that is unread because the person marked it, not because a cycle finished", () => {
  it("marks a read Done that turns unread (Mark unread), the very render it does", () => {
    expect(run([row("done-seen")], [row("done-unseen")])).toEqual([undefined, true]);
  });

  it("marks a read Done that turns unread while finished stays the same", () => {
    expect(run([row("done-seen", { finished: 2 })], [row("done-unseen", { finished: 2 })])).toEqual([undefined, true]);
  });

  // The sessions stream keeps only the latest value, so a short cycle can run off screen with its Working never reaching the UI.
  it("does not mark a read Done that turns unread with a finished turn more: a cycle ran in between", () => {
    expect(run([row("done-seen", { finished: 2 })], [row("done-unseen", { finished: 3 })])).toEqual([undefined, undefined]);
  });

  it("drops the mark when another cycle finishes while the row stays unread", () => {
    expect(run([row("done-seen", { finished: 2 })], [row("done-unseen", { finished: 2 })], [row("done-unseen", { finished: 3 })])).toEqual([undefined, true, undefined]);
  });

  it("keeps the mark while the row stays unread, and across other updates", () => {
    expect(run([row("done-seen")], [row("done-unseen")], [row("done-unseen", { name: "Renamed" })])).toEqual([undefined, true, true]);
  });

  it("does not mark a cycle that finishes unseen (working to Done)", () => {
    expect(run([row("working")], [row("done-unseen")])).toEqual([undefined, undefined]);
  });

  it("does not mark the first snapshot, nor a new row", () => {
    expect(run([row("done-unseen")])).toEqual([undefined]);
    const h = mountHook(() => useMarkedRows([row("working"), row("done-unseen", { id: "new" })]));
    expect(h.current.map((r) => r.marked)).toEqual([undefined, undefined]);
    h.unmount();
  });

  it("drops the mark once the row leaves unread, so the next finished cycle draws its check", () => {
    expect(run([row("done-seen")], [row("done-unseen")], [row("working")], [row("done-unseen")])).toEqual([undefined, true, undefined, undefined]);
  });

  // A subagent may ask after the turn: nothing finished, and the Done that comes back is the one the person marked (#801).
  it("keeps the mark across a wait that finishes no turn, while the row stays unread", () => {
    const at = (status: GlyphKind) => row(status, { finished: 2, unread: true });
    expect(run([row("done-seen", { finished: 2 })], [at("done-unseen")], [at("needs-question")], [at("done-unseen")]).at(-1)).toBe(true);
  });

  it("marks again when the person looks and marks it unread once more", () => {
    expect(run([row("done-seen")], [row("done-unseen")], [row("done-seen")], [row("done-unseen")])).toEqual([undefined, true, undefined, true]);
  });

  it("tells rows apart", () => {
    let rows = [row("done-seen"), row("working", { id: "two" })];
    const g = mountHook(() => useMarkedRows(rows));
    rows = [row("done-unseen"), row("done-unseen", { id: "two" })];
    expect(g.rerender().map((r) => r.marked)).toEqual([true, undefined]);
    g.unmount();
  });

  it("returns the same list while nothing about the marks changes", () => {
    const rows = [row("working")];
    const h = mountHook(() => useMarkedRows(rows));
    const first = h.current;
    expect(h.rerender()).toBe(first);
    h.unmount();
  });
});
