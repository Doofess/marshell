import { describe, expect, it } from "vitest";
import { APPROVALS } from "../approval/fixtures";
import type { ApprovalRequest } from "../approval/types";
import { LANE, laneLayout, nextUnread, nextWaiting, orderLane, pending } from "./laneLayout";

const req = (id: string, waitingMs: number, phase: "pending" | "terminal" = "pending"): ApprovalRequest => ({
  ...APPROVALS.safeBash,
  id,
  waitingMs,
  state: phase === "pending" ? { phase: "pending" } : { phase: "terminal" },
});

describe("order", () => {
  it("is oldest waiting first, so waiting is first-in first-out", () => {
    expect(orderLane([req("b", 10), req("a", 500), req("c", 60)]).map((r) => r.id)).toEqual(["a", "c", "b"]);
  });
  it("breaks ties by id so the order never flickers", () => {
    expect(orderLane([req("z", 5), req("a", 5)]).map((r) => r.id)).toEqual(["a", "z"]);
  });
  it("does not mutate its input", () => {
    const input = [req("b", 1), req("a", 2)];
    orderLane(input);
    expect(input.map((r) => r.id)).toEqual(["b", "a"]);
  });
  it("counts only pending requests", () => {
    expect(pending([req("a", 1), req("b", 2, "terminal")]).map((r) => r.id)).toEqual(["a"]);
  });
});

describe("nextWaiting (Ctrl+Shift+N)", () => {
  it("is the oldest request a card can answer, ahead of an older one that asks in its terminal", () => {
    const own = { ...req("t", 900), terminalOnly: true };
    expect(nextWaiting([req("b", 10), own, req("a", 500)])).toEqual({ kind: "card", request: expect.objectContaining({ id: "a" }) });
  });
  it("is the oldest session asking in its own terminal when no card can answer", () => {
    const older = { ...req("t1", 900), terminalOnly: true };
    const newer = { ...req("t2", 50), terminalOnly: true };
    expect(nextWaiting([newer, older])).toEqual({ kind: "terminal", request: expect.objectContaining({ id: "t1" }) });
  });
  it("is nothing when only answered requests are left", () => {
    expect(nextWaiting([req("a", 1, "terminal")])).toBeNull();
  });
});

describe("nextUnread (Ctrl+Shift+Alt+N)", () => {
  const term = (tab_id: string, oldest: number | null | undefined) => ({ tab_id, turns: oldest === undefined ? undefined : { finished: 1, seen: oldest === null ? 1 : 0, oldest_unread_ms: oldest } });

  it("is the oldest unread terminal, as Next waiting is the oldest waiting one", () => {
    expect(nextUnread([term("b", 3000), term("a", 1000), term("c", 2000)], null)).toBe("a");
  });
  it("breaks ties by id so the order never flickers", () => {
    expect(nextUnread([term("z", 5), term("a", 5)], null)).toBe("a");
  });
  it("skips a terminal that is read, and one that has no turns", () => {
    expect(nextUnread([term("read", null), term("plain", undefined), term("new", 9)], null)).toBe("new");
  });
  it("skips the terminal on screen, so a quick second press does not come back to it", () => {
    expect(nextUnread([term("shown", 1), term("other", 2)], "shown")).toBe("other");
  });
  it("is nothing when the only unread terminal is the one on screen, or none is unread", () => {
    expect(nextUnread([term("shown", 1), term("read", null)], "shown")).toBeNull();
    expect(nextUnread([term("read", null)], null)).toBeNull();
    expect(nextUnread([], null)).toBeNull();
  });
  it("does not mutate its input", () => {
    const input = [term("b", 2), term("a", 1)];
    nextUnread(input, null);
    expect(input.map((t) => t.tab_id)).toEqual(["b", "a"]);
  });
});

describe("layout (review focus 3): the lane never scrolls", () => {
  it("is no height at all when nothing waits", () => {
    expect(laneLayout(0, 800)).toEqual({ height: 0, clipped: false, hiddenCount: 0, expanded: false, visible: 0 });
  });
  it("sizes one expanded card and a 36 px row for each other", () => {
    expect(laneLayout(1, 1000).height).toBe(LANE.expanded);
    expect(laneLayout(2, 1000).height).toBe(LANE.expanded + LANE.collapsed);
    expect(laneLayout(2, 1000)).toEqual({ height: LANE.expanded + LANE.collapsed, clipped: false, hiddenCount: 0, expanded: true, visible: 2 });
  });
  it("never exceeds 40% of the sidebar: it shows whole rows only and counts what it left out", () => {
    const l = laneLayout(8, 800);
    const fits = Math.floor((320 - LANE.expanded) / LANE.collapsed);
    expect(l.expanded).toBe(true);
    expect(l.visible).toBe(1 + fits);
    expect(l.height).toBe(LANE.expanded + fits * LANE.collapsed);
    expect(l.height).toBeLessThanOrEqual(320);
    expect(l.hiddenCount).toBe(8 - l.visible);
    expect(l.clipped).toBe(true);
  });
  it("never cuts a row in half: the height is always the sum of whole parts", () => {
    for (const n of [1, 2, 3, 5, 12, 30])
      for (const h of [200, 400, 520, 640, 800, 1000, 1400]) {
        const l = laneLayout(n, h);
        const parts = l.expanded ? LANE.expanded + (l.visible - 1) * LANE.collapsed : l.visible * LANE.collapsed;
        expect(l.height, `${n} in ${h}`).toBe(parts);
        expect(l.visible + l.hiddenCount, `${n} in ${h}`).toBe(n);
      }
  });
  it("copes with twelve requests in a short sidebar: the card is too tall for 40%, so it shows one-liners only", () => {
    const l = laneLayout(12, 400);
    expect(l.expanded).toBe(false);
    expect(l.height).toBeLessThanOrEqual(0.4 * 400);
    expect(l.visible).toBe(Math.floor(160 / LANE.collapsed));
    expect(l.hiddenCount).toBe(12 - l.visible);
    expect(l.clipped).toBe(true);
  });
  it("keeps no room for a card when no card can be targeted: sessions asking in their own terminals are one-liners", () => {
    expect(laneLayout(2, 740, false)).toEqual({ height: 2 * LANE.collapsed, clipped: false, hiddenCount: 0, expanded: false, visible: 2 });
    const l = laneLayout(12, 400, false);
    expect(l).toEqual({ height: 4 * LANE.collapsed, clipped: true, hiddenCount: 8, expanded: false, visible: 4 });
  });
  it("shows nothing for nonsense heights", () => {
    for (const h of [0, Number.NaN, -5]) {
      const l = laneLayout(3, h);
      expect(l.height).toBe(0);
      expect(l.visible).toBe(0);
      expect(l.hiddenCount).toBe(3);
    }
    expect(laneLayout(-1, 800).height).toBe(0);
  });
});
