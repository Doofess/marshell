import type { ApprovalRequest } from "../approval/types";

/** docs/PLAN.md "Layout": no header; the targeted card expands (up to 256 px, the measured height of the real card), the others are 36 px one-liners; at most 40% of the sidebar, in whole rows (it never scrolls). */
export const LANE = { expanded: 256, collapsed: 36, maxShare: 0.4 } as const;

export const pending = (items: ApprovalRequest[]): ApprovalRequest[] => items.filter((r) => r.state.phase === "pending");
export const pendingSessionCount = (items: ApprovalRequest[]): number => new Set(pending(items).map((r) => r.tab)).size;

/** Oldest waiting first (docs/PLAN.md section 7: first in, first out). Ties break by id. */
export function orderLane(items: ApprovalRequest[]): ApprovalRequest[] {
  return [...items].sort((a, b) => b.waitingMs - a.waitingMs || a.id.localeCompare(b.id));
}

/** Where Ctrl+Shift+N goes: the lane's target card (the oldest request a card can answer), else the oldest session asking in its own terminal. */
export function nextWaiting(items: ApprovalRequest[]): { kind: "card" | "terminal"; request: ApprovalRequest } | null {
  const waiting = orderLane(pending(items));
  const card = waiting.find((r) => !r.terminalOnly);
  if (card) return { kind: "card", request: card };
  return waiting[0] ? { kind: "terminal", request: waiting[0] } : null;
}

/**
 * Where Ctrl+Shift+Alt+N goes: the oldest unread terminal of the terminal list, ties by id, never the one on screen (a quick second
 * press must not come back to it before the core hears it was seen). The shell panel's terminal is no list entry (its turns arrive
 * beside the list, `SessionsSnapshot.shell_panel`), so it is never picked. Null when there is nowhere to go.
 */
export function nextUnread(list: ReadonlyArray<{ tab_id: string; turns?: { oldest_unread_ms: number | null } }>, onScreen: string | null): string | null {
  let best: { id: string; since: number } | null = null;
  for (const t of list) {
    const since = t.turns?.oldest_unread_ms;
    if (since == null || t.tab_id === onScreen) continue;
    if (best === null || since < best.since || (since === best.since && t.tab_id.localeCompare(best.id) < 0)) best = { id: t.tab_id, since };
  }
  return best?.id ?? null;
}

export type LaneLayout = {
  height: number;
  /** True when the lane shows less than its natural layout; never a scroll, the rest is reached by its row and Ctrl+Shift+N. */
  clipped: boolean;
  hiddenCount: number;
  /** Whether the oldest request is the full card (it is not when the 40% cap is shorter than the card). */
  expanded: boolean;
  /** How many requests are on screen. */
  visible: number;
};

/**
 * The lane never scrolls. It shows whole rows up to 40% of the sidebar and leaves the rest to its row and Ctrl+Shift+N.
 * When even one card would not fit in 40%, it shows one-liners only. `card` is whether a card can be targeted at all
 * (`nextWaiting`): when every waiting session asks in its own terminal, no room is kept for one.
 */
export function laneLayout(count: number, sidebarHeight: number, card = true): LaneLayout {
  const n = Number.isFinite(count) ? Math.max(0, Math.floor(count)) : 0;
  if (n === 0) return { height: 0, clipped: false, hiddenCount: 0, expanded: false, visible: 0 };
  const max = Number.isFinite(sidebarHeight) && sidebarHeight > 0 ? Math.floor(sidebarHeight * LANE.maxShare) : 0;
  const natural = LANE.expanded + (n - 1) * LANE.collapsed;
  if (card && natural <= max) return { height: natural, clipped: false, hiddenCount: 0, expanded: true, visible: n };
  if (card && max >= LANE.expanded) {
    const fits = Math.floor((max - LANE.expanded) / LANE.collapsed);
    const visible = 1 + fits;
    return { height: LANE.expanded + fits * LANE.collapsed, clipped: true, hiddenCount: n - visible, expanded: true, visible };
  }
  const visible = Math.min(n, Math.max(0, Math.floor(max / LANE.collapsed)));
  // With no card to show, one-liners are the natural layout, so it is clipped only when a row is left out.
  return { height: visible * LANE.collapsed, clipped: card || visible < n, hiddenCount: n - visible, expanded: false, visible };
}
