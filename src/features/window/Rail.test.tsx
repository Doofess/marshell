import { isValidElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { pulseRef } from "../sidebar/pulseClock";
import type { RowModel } from "../sidebar/types";
import { Rail } from "./Rail";

const rows = ["needs-permission", "working", "done-unseen"].map((id) => FIXTURES.find((f) => f.id === id)!);

describe("Rail", () => {
  it("has one button per session with its vendor mark and a small status glyph, and no letters", () => {
    const h = renderToStaticMarkup(<Rail rows={rows} needsYou={1} />);
    const items = h.match(/<button[^>]*rail__item[\s\S]*?<\/button>/g)!;
    expect(items.length).toBe(3);
    for (const item of items) expect(item).toMatch(/class="agent-mark"[^>]*width="20"/);
    expect(items[2]).toMatch(/class="status-glyph"[^>]*width="12"/);
    expect(h).not.toContain("data-mono");
  });
  // #801: a waiting tab's item pulses instead of wearing a small badge; the count at the top stays.
  it.each<RowModel["status"]>(["needs-permission", "needs-question"])("draws no small badge on a %s item, and keeps the count at the top", (status) => {
    const h = renderToStaticMarkup(<Rail rows={[{ ...rows[0]!, status }]} needsYou={1} />);
    const [item] = h.match(/<button[^>]*rail__item[\s\S]*?<\/button>/g)!;
    expect(item).not.toContain("status-glyph");
    expect(item).toContain("data-calls");
    expect(item).toContain("data-pulse");
    expect(h.slice(h.indexOf("rail__badge"), h.indexOf("rail__item"))).toContain("status-glyph");
  });
  it("hands a pulsing item to the pulse's clock, and no other", () => {
    const found: unknown[] = [];
    const walk = (node: unknown) => {
      if (Array.isArray(node)) node.forEach(walk);
      else if (isValidElement<{ children?: unknown; ref?: unknown; className?: string }>(node)) {
        if (node.type === "button" && node.props.className?.includes("rail__item")) found.push(node.props.ref);
        walk(node.props.children);
      }
    };
    walk(Rail({ rows, needsYou: 1 }));
    // A wait, a working tab and an unread Done.
    expect(found).toEqual([pulseRef, undefined, pulseRef]);
  });
  // The owner's decision of 2027-01-01: the folded sidebar's item pulses for a Done nobody has seen, as the row does.
  it("pulses an unread Done and keeps its check, and neither tints nor pulses one the person marked unread", () => {
    const done = rows[2]!;
    const item = (row: RowModel) => renderToStaticMarkup(<Rail rows={[row]} needsYou={0} selectedId={row.id} />).match(/<button[^>]*rail__item[\s\S]*?<\/button>/)![0];
    expect(item(done)).toContain("data-calls");
    expect(item(done)).toContain("data-pulse");
    expect(item(done)).toContain('data-kind="done-unseen"');
    expect(item({ ...done, muted: true })).toContain("data-calls");
    expect(item({ ...done, muted: true })).not.toContain("data-pulse");
    for (const row of [{ ...done, marked: true }, { ...done, status: "done-seen" as const }]) {
      expect(item(row)).not.toContain("data-calls");
      expect(item(row)).not.toContain("data-pulse");
    }
  });
  it("pulses an item as the row does: a session tab always, a shell tab only while it isn't the selected one, a muted tab never", () => {
    const pulses = (row: RowModel, props: { selectedId?: string; visibleIds?: string[] } = {}) =>
      renderToStaticMarkup(<Rail rows={[row]} needsYou={0} {...props} />).includes("data-pulse");
    const session = rows[0]!;
    const shell: RowModel = { ...session, agent: "powershell" };
    expect(pulses(session, { selectedId: session.id })).toBe(true);
    expect(pulses(shell, { selectedId: "other" })).toBe(true);
    expect(pulses(shell, { selectedId: shell.id })).toBe(false);
    // Under History no item is on screen, and the tab is still the selected one.
    expect(pulses(shell, { selectedId: shell.id, visibleIds: [] })).toBe(false);
    expect(pulses({ ...session, muted: true })).toBe(false);
    expect(pulses(rows[1]!)).toBe(false);
  });
  it("labels each button with the same text the row has", () => {
    const h = renderToStaticMarkup(<Rail rows={rows} needsYou={1} />);
    expect(h).toContain("Claude Sonnet 5.5, Needs you: permission");
    expect(h).toContain("billing, ");
  });
  it("gives a recognised harness's button its mark and no glyph, and its label no status", () => {
    const grok: RowModel = { ...rows[0]!, id: "g", name: "Grok Build", status: "none", phrase: "", agent: "grok" };
    const h = renderToStaticMarkup(<Rail rows={[grok]} needsYou={0} />);
    expect(h).toContain('data-agent="grok"');
    expect(h).not.toContain("status-glyph");
    expect(h).not.toMatch(/aria-label="[^"]*(Needs you|Working|Idle|Done|Ended)/i);
  });
  it("stacks a needs-you badge with a count at the top, only when something waits", () => {
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={2} />)).toContain("rail__badge");
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} />)).not.toContain("rail__badge");
  });
  it("marks the selected session", () => {
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} selectedId="working" />)).toContain('aria-current="true"');
  });
  it("marks every visible session, the focused one keeping aria-current", () => {
    const h = renderToStaticMarkup(<Rail rows={rows} needsYou={0} visibleIds={["needs-permission", "working"]} selectedId="working" />);
    const items = h.match(/<button[^>]*rail__item[^>]*>/g)!;
    expect(items.filter((i) => i.includes("data-visible")).length).toBe(2);
    expect(items[1]).toContain('aria-current="true"');
    expect(items[1]).toContain("data-visible");
    expect(items[0]).not.toContain("aria-current");
    expect(items[2]).not.toContain("data-visible");
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} selectedId="working" />)).not.toContain("data-visible");
  });
  it("does not mark the store's selection when it is in no visible pane", () => {
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} visibleIds={["working"]} selectedId="needs-permission" />)).not.toContain("aria-current");
  });
  it("carries the agent so the brand stripe colours", () => {
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} />)).toContain('data-agent="claude"');
  });
  it("shows a working session as its animated vendor mark, not a glyph (the user's answer: the rail uses the mark)", () => {
    const working = FIXTURES.find((f) => f.id === "working")!;
    const h = renderToStaticMarkup(<Rail rows={[working]} needsYou={0} />);
    expect(h).toContain("agent-mark");
    expect(h).toContain("data-working");
    expect(h).not.toContain('data-kind="working"');
    const other = renderToStaticMarkup(<Rail rows={[FIXTURES.find((f) => f.id === "done-unseen")!]} needsYou={0} />);
    expect(other).toContain('data-kind="done-unseen"');
  });
});

describe("Rail (unread)", () => {
  const unread = FIXTURES.find((f) => f.id === "done-unseen")!;
  const read = FIXTURES.find((f) => f.id === "done-seen")!;
  const items = (h: string) => h.match(/<button[^>]*rail__item[\s\S]*?<\/button>/g)!;

  it("draws a small dot on an unread session's mark, hidden from the screen reader", () => {
    const [item] = items(renderToStaticMarkup(<Rail rows={[unread]} needsYou={0} />));
    expect(item).toContain('class="rail__dot" aria-hidden="true"');
  });
  it("draws none on a read session", () => {
    expect(renderToStaticMarkup(<Rail rows={[read]} needsYou={0} />)).not.toContain("rail__dot");
  });
  it.each<RowModel["status"]>(["error", "working", "ended", "done-unseen"])("draws it on an unread %s session too, beside that glyph", (status) => {
    const [item] = items(renderToStaticMarkup(<Rail rows={[{ ...unread, status }]} needsYou={0} />));
    expect(item).toContain("rail__dot");
  });
  it("says unread in the button's name, right after the session's name, and not unseen", () => {
    const [item] = items(renderToStaticMarkup(<Rail rows={[unread]} needsYou={0} />));
    expect(item).toContain(`aria-label="${unread.name}, unread, `);
    expect(item).not.toMatch(/aria-label="[^"]*unseen/i);
  });
  it("marks a muted session's item, so its check does not play its draw", () => {
    const muted = items(renderToStaticMarkup(<Rail rows={[{ ...unread, muted: true }, read]} needsYou={0} />));
    expect(muted[0]).toContain("data-muted");
    expect(/<svg class="status-glyph"[^>]*>/.exec(muted[0]!)![0]).toContain("data-muted");
    expect(muted[1]).not.toContain("data-muted");
  });
  it("marks the glyph of a session the person marked unread, so its check does not redraw", () => {
    const glyph = (row: RowModel) => /<svg class="status-glyph"[^>]*>/.exec(items(renderToStaticMarkup(<Rail rows={[row]} needsYou={0} />))[0]!)![0];
    expect(glyph({ ...unread, marked: true })).toContain("data-marked");
    expect(glyph(unread)).not.toContain("data-marked");
  });
  it("tells nothing of unread to the other rows' names", () => {
    expect(items(renderToStaticMarkup(<Rail rows={[read]} needsYou={0} />))[0]).not.toContain("unread");
  });
});

describe("Rail (accessibility gate)", () => {
  it("keeps the marks out of the button's name: the label says the session, the marks are pictures of it", () => {
    const h = renderToStaticMarkup(<Rail rows={rows} needsYou={0} />);
    expect(h).toContain(`aria-label="${rows[0]!.name}, `);
    expect(h).not.toContain("session-number");
    expect(h.match(/<span class="rail__mark" aria-hidden="true">/g)?.length).toBe(3);
  });
});

describe("Rail: the list scrolls", () => {
  const twenty = Array.from({ length: 20 }, (_, i) => ({ ...FIXTURES[0]!, id: `s${i}`, name: `session-${i + 1}` }));
  it("renders every session, however many, and no overflow button", () => {
    const h = renderToStaticMarkup(<Rail rows={twenty} needsYou={0} />);
    expect((h.match(/class="rail__item[ "]/g) ?? []).length).toBe(20);
    expect(h).not.toContain("rail__more");
    expect(h).not.toContain("show all");
  });
  it("has no palette tool: the top bar keeps it", () => {
    const h = renderToStaticMarkup(<Rail rows={twenty} needsYou={2} />);
    expect(h).not.toContain("rail__tools");
    expect(h).not.toContain("Command palette");
  });
  it("keeps the needs-you badge stack inside the list, at its top", () => {
    const h = renderToStaticMarkup(<Rail rows={twenty} needsYou={2} />);
    expect(h.indexOf("rail__badge")).toBeGreaterThan(h.indexOf('class="rail__list"'));
    expect(h.indexOf("rail__badge")).toBeLessThan(h.indexOf("rail__item"));
  });

  it("puts a Menu button after the sessions nav and outside it, only when the window can open the menu", () => {
    const h = renderToStaticMarkup(<Rail rows={rows} needsYou={0} onOpenMenu={() => {}} />);
    expect(h).toMatch(/<button[^>]*class="rail__menu"[^>]*aria-label="Menu"[^>]*aria-haspopup="menu"[^>]*aria-expanded="false"/);
    expect(h.indexOf("rail__menu")).toBeGreaterThan(h.indexOf("</nav>"));
    expect(h.indexOf('aria-label="Terminals"')).toBeGreaterThan(-1);
    expect(renderToStaticMarkup(<Rail rows={rows} needsYou={0} />)).not.toContain("rail__menu");
  });
});

describe("Rail: an idle tab draws no status glyph (#495)", () => {
  it("gives it its mark, no glyph, and a label that still says Idle for an agent", () => {
    const idle: RowModel = { ...rows[0]!, id: "i", status: "idle", phrase: "Idle" };
    const h = renderToStaticMarkup(<Rail rows={[idle]} needsYou={0} />);
    expect(h).toMatch(/class="agent-mark"[^>]*width="20"/);
    expect(h).not.toContain("status-glyph");
    expect(h).toContain("Idle");
  });
});

describe("Rail: a plain shell's button says nothing about idleness (#539)", () => {
  it("names a shell at its prompt with no status word", () => {
    const shell: RowModel = { id: "p", name: "pwsh", project: "my-app", projectKey: "my-app", agent: "powershell", status: "idle", phrase: "" };
    const h = renderToStaticMarkup(<Rail rows={[shell]} needsYou={0} />);
    expect(h).toContain('aria-label="pwsh, my-app. PowerShell."');
  });
});
