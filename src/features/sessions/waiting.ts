import type { ApprovalRequest } from "../approval/types";
import { nextWaiting } from "../lane/laneLayout";

/** What the announcer says for Next waiting with nowhere to go. */
export const NOTHING_NEEDS_YOU = "Nothing needs you";

/** The deepest edge fade of a scrolling list (Sidebar.css 24px, Rail.css 20px). */
const EDGE_FADE = "24px";

/** Scrolls a tab's row, the sidebar's or the rail's, into its list's view and clear of the edge fade; a row already clear stays put. */
export function revealRow(root: Pick<ParentNode, "querySelector">, tab: string): void {
  const row = root.querySelector<HTMLElement>(`[data-nav-row="${tab}"]`);
  if (!row) return;
  // Set for this scroll alone: a row that takes focus scrolls as it always did.
  row.style.scrollMarginBlock = EDGE_FADE;
  row.scrollIntoView({ block: "nearest" });
  row.style.scrollMarginBlock = "";
}

/** The calls Next waiting's arrival makes, so the order can be tested. */
export type WaitingArrival = {
  announce(text: string): void;
  select(tab: string): void;
  /** Runs `then` once the selection has been drawn (the window's next tick), so the focus lands on the terminal that was picked. */
  settle(then: () => void): void;
  focus(): void;
  /** Brings the tab's row, in the sidebar or the rail, into its list's view. */
  reveal(tab: string): void;
  /** Gives a held request's card the keyboard. */
  card(request: ApprovalRequest): void;
};

/**
 * Next waiting: the held request's card while there is one, else the terminal that has waited longest, brought forward and given the
 * keyboard. Its row is all that says the wait (#802), so the list scrolls to it. Focus only, never an answer.
 */
export function goToNextWaiting(requests: ApprovalRequest[], to: WaitingArrival): void {
  const next = nextWaiting(requests);
  if (next === null) return to.announce(NOTHING_NEEDS_YOU);
  if (next.kind === "card") return to.card(next.request);
  const { tab } = next.request;
  to.select(tab);
  to.settle(() => {
    to.focus();
    to.reveal(tab);
  });
}
