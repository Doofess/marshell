import { describe, expect, it } from "vitest";
import { APPROVALS } from "../approval/fixtures";
import type { ApprovalRequest } from "../approval/types";
import { goToNextWaiting, revealRow } from "./waiting";

const asking = (tab: string, waitingMs: number): ApprovalRequest => ({ ...APPROVALS.question, id: `terminal-${tab}`, tab, waitingMs, terminalOnly: true });

/** What the window does, in the order it is asked; `settle` runs at once, as the next tick would. */
function run(requests: ApprovalRequest[]) {
  const calls: string[] = [];
  goToNextWaiting(requests, {
    announce: (text) => calls.push(`announce ${text}`),
    select: (tab) => calls.push(`select ${tab}`),
    settle: (then) => {
      calls.push("settle");
      then();
    },
    focus: () => calls.push("focus terminal"),
    reveal: (tab) => calls.push(`reveal ${tab}`),
    card: (request) => calls.push(`card ${request.id}`),
  });
  return calls;
}

describe("revealRow", () => {
  function page(ids: string[]) {
    const scrolled: Array<{ id: string; options: ScrollIntoViewOptions; margin: string }> = [];
    const rows = ids.map((id) => ({
      id,
      style: { scrollMarginBlock: "" },
      scrollIntoView(this: { style: { scrollMarginBlock: string } }, options: ScrollIntoViewOptions) {
        scrolled.push({ id, options, margin: this.style.scrollMarginBlock });
      },
    }));
    const root = { querySelector: (selector: string) => rows.find((r) => selector === `[data-nav-row="${r.id}"]`) ?? null } as unknown as Pick<ParentNode, "querySelector">;
    return { root, rows, scrolled };
  }

  it("scrolls the tab's row, sidebar's or rail's, no further than brings it clear of the list's edge fade", () => {
    const { root, rows, scrolled } = page(["a", "b"]);
    revealRow(root, "b");
    expect(scrolled).toEqual([{ id: "b", options: { block: "nearest" }, margin: "24px" }]);
    // The margin is for this scroll alone: a row that takes focus scrolls as it always did.
    expect(rows[1]!.style.scrollMarginBlock).toBe("");
  });
  it("does nothing for a tab with no row, as in focus mode", () => {
    const { root, scrolled } = page([]);
    expect(() => revealRow(root, "a")).not.toThrow();
    expect(scrolled).toEqual([]);
  });
});

describe("goToNextWaiting (Ctrl+Shift+N)", () => {
  it("brings the longest wait's tab forward, then gives its terminal the keyboard and brings its row into view", () => {
    expect(run([asking("new", 5_000), asking("old", 90_000)])).toEqual(["select old", "settle", "focus terminal", "reveal old"]);
  });
  it("says so when nothing waits", () => {
    expect(run([])).toEqual(["announce Nothing needs you"]);
    expect(run([{ ...asking("a", 1), state: { phase: "terminal" } }])).toEqual(["announce Nothing needs you"]);
  });
  it("goes to a held request's card first, and moves no terminal", () => {
    expect(run([asking("old", 900_000), APPROVALS.safeBash])).toEqual([`card ${APPROVALS.safeBash.id}`]);
  });
});
