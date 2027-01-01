import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { APPROVALS } from "../approval/fixtures";
import type { ApprovalRequest } from "../approval/types";
import { Lane } from "./Lane";
import { laneLayout } from "./laneLayout";
import { nameContainsLabel } from "../../lib/labelInName";

const html = (requests: ApprovalRequest[] = [APPROVALS.safeBash, APPROVALS.question], h = 800) => renderToStaticMarkup(<Lane requests={requests} sidebarHeight={h} />);

describe("Lane", () => {
  it("renders nothing when nothing waits and nothing is settled", () => {
    expect(html([])).toBe("");
  });
  it("has no header, heading or count, and keeps its region name", () => {
    const h = html();
    for (const x of ["lane__header", "<h2", "All clear", "Needs you ·", "lane__more"]) expect(h, x).not.toContain(x);
    expect(h).toContain('aria-label="Needs you"');
    expect(h).toContain("approve-card");
    expect(h).toContain("lane-row");
  });
  it("expands only the oldest waiting request and shows the rest as one-liners", () => {
    const h = html();
    expect((h.match(/data-phase="pending"/g) ?? []).length).toBe(1);
    expect(h).toContain("Which AWS region");
    expect((h.match(/class="lane-row"/g) ?? []).length).toBe(1);
    expect(h.indexOf("Which AWS region")).toBeLessThan(h.indexOf("lane-row"));
  });
  const many = Array.from({ length: 12 }, (_, i) => ({ ...APPROVALS.safeBash, id: `r${i}`, waitingMs: 1000 * (i + 1) }));
  it("never offers a +N more button, even when it had to leave requests out", () => {
    const h = html(many, 800);
    expect(h).not.toContain("more");
    expect(h).toContain('data-clipped="true"');
  });
  it("renders only the requests that fit, so nothing hidden can take keyboard focus", () => {
    const h = html(many, 800);
    const shown = (h.match(/class="lane-row"/g) ?? []).length + (h.match(/data-phase="pending"/g) ?? []).length;
    expect(shown).toBe(laneLayout(12, 800).visible);
    expect(shown).toBeLessThan(12);
  });
  it("never offers a scroll, and lists exactly the rows laneLayout says", () => {
    const h = html(many, 400);
    expect(h).not.toContain("data-scrolls");
    expect(h).not.toContain("more");
    expect((h.match(/role="listitem"/g) ?? []).length).toBe(laneLayout(12, 400).visible);
  });
  it("ignores requests that are no longer pending", () => {
    expect(html([APPROVALS.receipt])).not.toContain("lane-row");
  });
});

describe("Lane (accessibility gate)", () => {
  it("is not a live region itself", () => {
    expect(html()).not.toMatch(/role="status"|aria-live/);
  });
  it("names a one-liner with the text it shows, in order, then what the glyph says", () => {
    const h = html();
    expect(h).toContain('aria-label="billing Run a command 1m. Needs permission."');
    expect(h).toMatch(/lane-row__name"[^>]*>billing<\/span> <span class="lane-row__what"/);
  });
});

describe("Lane (live entries)", () => {
  const waitingRow: ApprovalRequest = { ...APPROVALS.question, id: "terminal-t9", tab: "t9", terminalOnly: true, waitingMs: 90_000, session: { name: "web", agent: "claude" }, detail: { kind: "question", question: "Pick a region", options: [] } };
  it("shows the held request as the card, and nothing for a terminal that has waited longer", () => {
    const h = html([waitingRow, APPROVALS.safeBash]);
    expect((h.match(/data-phase="pending"/g) ?? []).length).toBe(1);
    expect(h).toContain("Run a command");
    expect(h).not.toContain("lane-row");
  });
  it("draws nothing at all for terminals that ask in their own terminals (#802)", () => {
    const other: ApprovalRequest = { ...waitingRow, id: "terminal-t4", tab: "t4", waitingMs: 30_000, asks: "permission" };
    expect(html([waitingRow, other])).toBe("");
  });
  it("names a row and a card with <1m for a wait under a minute, and the name holds what they show", () => {
    const quick = { ...APPROVALS.question, waitingMs: 12_000, session: { name: "web", agent: "claude" as const } };
    const row = html([APPROVALS.safeBash, quick]);
    expect(row).toContain("web Has a question &lt;1m. Has a question.");
    expect(row).not.toContain("12s");
    const rowOnly = /<button[^>]*class="lane-row"[\s\S]*?<\/button>/.exec(row)![0];
    expect(nameContainsLabel(rowOnly)).toBe(true);
    expect(html([{ ...APPROVALS.safeBash, waitingMs: 12_000 }])).toContain("&lt;1m");
  });
  it("shows a receipt above the waiting ones without counting it", () => {
    const h = html([{ ...APPROVALS.safeBash, state: { phase: "decided", verdict: "allowed" } }, APPROVALS.question]);
    expect(h).toContain("Allowed · npm test");
  });
});
