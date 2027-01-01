import { readFileSync } from "node:fs";
import type { ReactElement } from "react";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FIXTURES } from "./fixtures";
import { pulseRef } from "./pulseClock";
import { SessionRow } from "./SessionRow";
import type { RowModel } from "./types";

describe("SessionRow", () => {
  it("has one fixture per glyph state (and the manual CLI's running) plus the modifiers", () => {
    const kinds = new Set(FIXTURES.map((f) => f.status));
    expect(kinds.size).toBe(12);
    expect(FIXTURES.some((f) => f.muted)).toBe(true);
    expect(FIXTURES.some((f) => f.elevated)).toBe(true);
    expect(FIXTURES.some((f) => f.mode === "bypass")).toBe(true);
    expect(FIXTURES.some((f) => f.contextPct === undefined)).toBe(true);
  });
  for (const density of ["comfortable", "expanded"] as const)
    it(`renders every fixture in ${density}`, () => {
      for (const row of FIXTURES) {
        const html = renderToStaticMarkup(<SessionRow row={row} density={density} />);
        expect(html, row.id).toContain(`data-density="${density}"`);
        expect(html, row.id).toContain(`data-agent="${row.agent}"`);
        expect(html, row.id).toContain("aria-label=");
      }
    });
  it("shows line 2 in every density", () => {
    const row = FIXTURES[0]!;
    for (const density of ["comfortable", "expanded"] as const)
      expect(renderToStaticMarkup(<SessionRow row={row} density={density} />), density).toContain("session-row__phrase");
  });
  it("shows usage only when expanded", () => {
    const row = FIXTURES.find((f) => f.usage)!;
    expect(renderToStaticMarkup(<SessionRow row={row} density="comfortable" />)).not.toContain(" in · ");
    expect(renderToStaticMarkup(<SessionRow row={row} density="expanded" />)).toContain(" in · ");
  });
  it("shows no usage line and no context ring when the context data is unknown", () => {
    const row = FIXTURES.find((f) => f.id === "unknown")!;
    const html = renderToStaticMarkup(<SessionRow row={row} density="expanded" />);
    expect(html).not.toContain("session-row__usage");
    expect(html).not.toContain("context-ring");
  });
  it("never puts a literal colour in markup", () => {
    for (const row of FIXTURES)
      expect(renderToStaticMarkup(<SessionRow row={row} density="expanded" />)).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
});

describe("SessionRow (final review)", () => {
  const row = FIXTURES.find((f) => f.id === "needs-permission")!;
  it("is an option in a listbox with roving focus", () => {
    const sel = renderToStaticMarkup(<SessionRow row={row} density="comfortable" selected tabStop />);
    expect(sel).toContain('role="option"');
    expect(sel).toContain('aria-selected="true"');
    expect(sel).toContain('tabindex="0"');
    const other = renderToStaticMarkup(<SessionRow row={row} density="comfortable" />);
    expect(other).toContain('aria-selected="false"');
    expect(other).toContain('tabindex="-1"');
  });
  it("draws no bar on the focused pane's row, and still marks it for the forced-colours outline (#425)", () => {
    for (const density of ["comfortable", "expanded"] as const) {
      const html = renderToStaticMarkup(<SessionRow row={row} density={density} selected focused />);
      expect(html, density).not.toContain("session-row__bar");
      expect(html, density).toContain('data-focused="true"');
      expect(html, density).toContain('aria-selected="true"');
    }
  });
  it("marks muted rows so their badge does not bounce", () => {
    expect(renderToStaticMarkup(<SessionRow row={{ ...row, muted: true }} density="comfortable" />)).toContain("data-muted");
  });
  it("lets the browser pick the direction of names, projects and branches", () => {
    const html = renderToStaticMarkup(<SessionRow row={FIXTURES.find((f) => f.id === "rtl")!} density="comfortable" />);
    expect(html.match(/dir="auto"/g)?.length).toBeGreaterThanOrEqual(3);
  });
  it("renders no empty branch head, so the tail never reads as a whole word", () => {
    const html = renderToStaticMarkup(<SessionRow row={{ ...row, branch: "main" }} density="comfortable" />);
    expect(html).not.toContain("session-row__branch-head");
    expect(html).toContain("session-row__branch-tail");
  });
  it("has fixtures for the crowded cases at 200 px", () => {
    expect(FIXTURES.some((f) => f.id === "crowded")).toBe(true);
    expect(FIXTURES.some((f) => f.id === "emoji-name")).toBe(true);
    expect(FIXTURES.some((f) => f.id === "muted-needs-you" && f.muted && f.status === "needs-permission")).toBe(true);
  });
});

describe("SessionRow (unread)", () => {
  const done: RowModel = { ...FIXTURES.find((f) => f.id === "done-seen")!, name: "claude", agent: "claude", model: "Opus 5.5", phrase: "", project: "", projectKey: "", branch: undefined, contextPct: undefined, ageMs: undefined };
  const html = (row: RowModel) => renderToStaticMarkup(<SessionRow row={row} density="comfortable" />);
  const unreadOf = (status: RowModel["status"]): RowModel => ({ ...done, status, unread: true });

  it("draws the bold-name flag, the dot and its tooltip on an unread Done, with the vivid check", () => {
    const h = html(unreadOf("done-unseen"));
    expect(h).toContain("data-unread");
    expect(h).toContain('class="session-row__unread" title="Unread: finished since you last looked"');
    expect(h).toContain('data-kind="done-unseen"');
  });
  it.each<RowModel["status"]>(["done-unseen", "error", "working", "ended"])("draws the flag and the dot on an unread %s row, whatever the glyph", (status) => {
    const h = html(unreadOf(status));
    expect(h).toContain("data-unread");
    expect(h).toContain("session-row__unread");
  });
  it("keeps the glyph of what the terminal does now on an unread Error and Exited row", () => {
    expect(html(unreadOf("error"))).toContain('data-kind="error"');
    expect(html(unreadOf("ended"))).toContain('data-kind="ended"');
  });
  it("draws the thin check, no flag and no dot on a read Done", () => {
    const h = html({ ...done, status: "done-seen" });
    expect(h).toContain('data-kind="done-seen"');
    expect(h).not.toContain("data-unread");
    expect(h).not.toContain("session-row__unread");
  });
  it("puts the dot right after the name, ahead of the project", () => {
    const h = html({ ...unreadOf("done-unseen"), project: "my-app", projectKey: "my-app" });
    expect(h).toMatch(/session-row__name"[^>]*>[^<]*<\/span> <span class="session-row__unread"[^>]*><\/span><span class="session-row__project"/);
  });
  it("names it unread right after the name, and the glyph Done, never unseen", () => {
    for (const status of ["done-unseen", "done-seen"] as const) {
      const h = html({ ...unreadOf(status), project: "my-app", projectKey: "my-app" });
      expect(h).toContain('aria-label="claude, unread, my-app Opus 5.5. Claude Opus 5.5, Done."');
      expect(h).not.toMatch(/(aria-label|title)="[^"]*unseen/i);
    }
  });
  it("marks a muted unread row as muted, so its check does not play its draw", () => {
    const h = html({ ...unreadOf("done-unseen"), muted: true });
    expect(h).toContain("data-muted");
    expect(h).toContain("data-unread");
    expect(/<svg class="status-glyph"[^>]*>/.exec(h)![0]).toContain("data-muted");
  });
  it("marks the glyph of a row the person marked unread, so its check does not redraw", () => {
    expect(/<svg class="status-glyph"[^>]*>/.exec(html({ ...unreadOf("done-unseen"), marked: true }))![0]).toContain("data-marked");
    expect(/<svg class="status-glyph"[^>]*>/.exec(html(unreadOf("done-unseen")))![0]).not.toContain("data-marked");
  });
});

describe("SessionRow (agent mark and model)", () => {
  const working = FIXTURES.find((f) => f.id === "working")!;
  const lead = (html: string) => html.slice(html.indexOf("session-row__line1"));
  it("leads with the agent mark, not the status glyph", () => {
    const html = lead(renderToStaticMarkup(<SessionRow row={working} density="comfortable" />));
    expect(html.indexOf("agent-mark")).toBeGreaterThan(-1);
    expect(html.indexOf("agent-mark")).toBeLessThan(html.indexOf("session-row__name"));
  });
  it("puts the status glyph in the right cluster, before the timer", () => {
    const row = FIXTURES.find((f) => f.id === "done-seen")!;
    const html = renderToStaticMarkup(<SessionRow row={row} density="comfortable" />);
    const cluster = html.slice(html.indexOf("session-row__cluster"));
    expect(cluster).toContain('class="status-glyph"');
    expect(cluster.indexOf("status-glyph")).toBeLessThan(cluster.indexOf("session-row__time"));
    expect(html.slice(0, html.indexOf("session-row__cluster"))).not.toContain("status-glyph");
  });
  it("draws no separator after the model when the phrase is empty", () => {
    const html = renderToStaticMarkup(<SessionRow row={{ ...working, status: "idle", phrase: "", model: "Opus 5.5", subagents: undefined }} density="comfortable" />);
    const line2 = html.slice(html.indexOf("session-row__phrase"));
    expect(line2).toContain("Opus 5.5");
    expect(line2).not.toContain("session-row__sep");
  });
  it("shows the model first on line 2", () => {
    const html = renderToStaticMarkup(<SessionRow row={working} density="comfortable" />);
    const line2 = html.slice(html.indexOf("session-row__phrase"));
    expect(line2).toContain("session-row__model");
    expect(line2.indexOf("Opus 5.5")).toBeLessThan(line2.indexOf("Running npm test"));
  });
  it("omits the model on line 2 when the CLI does not report one, and never guesses", () => {
    const row = FIXTURES.find((f) => f.id === "unknown")!;
    expect(renderToStaticMarkup(<SessionRow row={row} density="comfortable" />)).not.toContain("session-row__model");
  });
  it("names the agent and model for screen readers and the tooltip", () => {
    const html = renderToStaticMarkup(<SessionRow row={working} density="comfortable" />);
    expect(html).toMatch(/aria-label="[^"]*Claude[^"]*Opus 5\.5/);
    expect(html).toMatch(/title="[^"]*Claude[^"]*Opus 5\.5/);
  });
  it("has only comfortable and expanded densities", () => {
    const css = readFileSync(new URL("./SessionRow.css", import.meta.url), "utf8");
    expect(css).not.toContain("data-density=\"compact\"");
    expect(readFileSync(new URL("../../styles/tokens.css", import.meta.url), "utf8")).not.toContain("--row-compact");
  });
});

describe("SessionRow (blocked rows stand out)", () => {
  const html = (id: string) => renderToStaticMarkup(<SessionRow row={FIXTURES.find((f) => f.id === id)!} density="comfortable" />);
  it("marks sessions waiting on the user as blocked: needs-you", () => {
    expect(html("needs-permission")).toContain('data-blocked="needs-you"');
    expect(html("needs-question")).toContain('data-blocked="needs-you"');
  });
  it("marks a stopped session as blocked: error", () => {
    expect(html("error")).toContain('data-blocked="error"');
  });
  it("leaves every other state alone", () => {
    for (const id of ["idle", "working", "done-unseen", "done-seen", "stuck", "ended", "limited"]) expect(html(id), id).not.toContain("data-blocked");
  });
  it("keeps a muted session that needs you marked, because it still needs you", () => {
    expect(html("muted-needs-you")).toContain('data-blocked="needs-you"');
  });
});

describe("SessionRow (working shows as a moving logo)", () => {
  const html = (id: string) => renderToStaticMarkup(<SessionRow row={FIXTURES.find((f) => f.id === id)!} density="comfortable" />);
  it("animates the vendor mark and drops the glyph from the cluster", () => {
    const h = html("working");
    expect(h).toContain("data-working");
    expect(h.slice(h.indexOf("session-row__cluster"))).not.toContain('data-kind="working"');
  });
  it("still says Working to a screen reader", () => {
    expect(html("working")).toContain("Working");
  });
  it("leaves the mark still on every other state", () => {
    for (const id of ["idle", "needs-permission", "done-unseen", "error", "ended"]) expect(html(id), id).not.toContain("data-working");
  });
  it("keeps the other states' glyph in the cluster", () => {
    const h = html("error");
    expect(h.slice(h.indexOf("session-row__cluster"))).toContain('data-kind="error"');
  });
});

// #801: a waiting row pulses instead of showing the padlock, the "?" and the wait time; its text says what is asked.
describe("SessionRow (a row that needs the person, #801)", () => {
  const find = (id: string) => FIXTURES.find((f) => f.id === id)!;
  const cluster = (h: string) => h.slice(h.indexOf("session-row__cluster"), h.indexOf("session-row__phrase"));
  const drawn = (h: string) => h.slice(h.indexOf(">") + 1).replace(/<[^>]+>/g, "");

  it.each(["needs-permission", "needs-question", "muted-needs-you"])("%s draws no badge and no wait time, and keeps the text", (id) => {
    const row = find(id);
    for (const density of ["comfortable", "expanded"] as const) {
      const h = renderToStaticMarkup(<SessionRow row={row} density={density} />);
      expect(cluster(h), density).not.toContain("status-glyph");
      expect(h, density).not.toContain("session-row__time");
      expect(drawn(h), density).toContain(row.phrase.replace(/'/g, "&#x27;").split("`")[0]!);
    }
  });
  it("still says the wait time in its spoken name, after the drawn text, which the name keeps in one piece (WCAG 2.5.3)", () => {
    const h = renderToStaticMarkup(<SessionRow row={{ ...find("needs-permission"), waitingMs: 65_000 }} density="comfortable" />);
    expect(h).toMatch(/aria-label="[^"]*fix\/retry-backoff Sonnet 5\.5 · Wants to run npm test\. Claude Sonnet 5\.5, Needs you: permission, 1m\./);
  });
  it("keeps the muted mark on a muted waiting row", () => {
    expect(cluster(renderToStaticMarkup(<SessionRow row={find("muted-needs-you")} density="comfortable" />))).toContain('data-kind="muted"');
  });
  it("keeps the time of a finished row", () => {
    expect(renderToStaticMarkup(<SessionRow row={find("done-seen")} density="comfortable" />)).toContain("session-row__time");
  });

  const pulses = (row: RowModel, props: { selected?: boolean; selectedTab?: boolean } = {}) =>
    renderToStaticMarkup(<SessionRow row={row} density="comfortable" {...props} />).includes("data-pulse");
  const session = find("needs-permission");
  const shell: RowModel = { ...find("needs-question"), agent: "powershell" };

  it("a session tab pulses whether it is selected or not", () => {
    expect(pulses(session)).toBe(true);
    expect(pulses(session, { selected: true, selectedTab: true })).toBe(true);
  });
  it("a shell tab pulses only while it isn't the selected tab", () => {
    expect(pulses(shell)).toBe(true);
    expect(pulses(shell, { selected: true })).toBe(false);
    // The selected tab stays selected while History covers it, when no row is drawn as on screen.
    expect(pulses(shell, { selected: false, selectedTab: true })).toBe(false);
  });
  it("a selected shell tab keeps its steady tint", () => {
    expect(renderToStaticMarkup(<SessionRow row={shell} density="comfortable" selected />)).toContain('data-blocked="needs-you"');
  });
  it("a muted tab does not pulse", () => {
    expect(pulses({ ...session, muted: true })).toBe(false);
    expect(pulses({ ...shell, muted: true })).toBe(false);
  });

  // The owner's decision of 2027-01-01: a finished turn nobody has looked at calls as a wait does, until the tab is selected.
  // A selected tab that finished behind another window pulses until the window is in front (`heeded`, useHeededDones).
  const done = find("done-unseen");
  const drawnRow = (row: RowModel) => renderToStaticMarkup(<SessionRow row={row} density="comfortable" />);
  it("a Done nobody has seen pulses, on the selected tab too, and stops once it is seen", () => {
    expect(pulses(done)).toBe(true);
    expect(pulses(done, { selected: true, selectedTab: true })).toBe(true);
    expect(pulses(find("done-seen"))).toBe(false);
    expect(drawnRow(done)).toContain("data-calls");
    expect(drawnRow(session)).toContain("data-calls");
    expect(drawnRow(find("done-seen"))).not.toContain("data-calls");
  });
  it("a muted Done keeps the steady tint and does not pulse", () => {
    expect(pulses({ ...done, muted: true })).toBe(false);
    expect(drawnRow({ ...done, muted: true })).toContain("data-calls");
  });
  it("a tab the person marked unread is a mark, not news: no pulse and no tint", () => {
    expect(pulses({ ...done, marked: true })).toBe(false);
    expect(drawnRow({ ...done, marked: true })).not.toContain("data-calls");
  });
  it("a Done the person has clicked neither pulses nor tints, and keeps its check and unread mark, muted or not", () => {
    for (const muted of [false, true]) {
      const row = { ...done, heeded: true, unread: true, muted };
      expect(pulses(row)).toBe(false);
      expect(drawnRow(row)).not.toContain("data-calls");
      expect(cluster(drawnRow(row))).toContain('data-kind="done-unseen"');
      expect(drawnRow(row)).toContain("session-row__unread");
    }
  });
  it("a wait is not ended by a click: it calls with the flag of an earlier Done", () => {
    expect(pulses({ ...session, heeded: true }, { selected: true, selectedTab: true })).toBe(true);
    expect(drawnRow({ ...session, heeded: true })).toContain("data-calls");
  });
  it("keeps a Done row's words, check, time and unread mark, and does not call it blocked", () => {
    const h = drawnRow({ ...done, unread: true });
    expect(h).not.toContain("data-blocked");
    expect(cluster(h)).toContain('data-kind="done-unseen"');
    expect(h).toContain("session-row__time");
    expect(h).toContain("session-row__unread");
    expect(drawn(h)).toContain(done.phrase);
  });
  it("hands a pulsing row to the pulse's clock, and no other", () => {
    const refOf = (row: RowModel) => (SessionRow({ row, density: "comfortable" }) as ReactElement<{ ref?: unknown }>).props.ref;
    expect(refOf(session)).toBe(pulseRef);
    expect(refOf(done)).toBe(pulseRef);
    for (const row of [find("done-seen"), { ...done, muted: true }, { ...done, heeded: true }]) expect(refOf(row)).toBeUndefined();
  });
  it("no other state pulses", () => {
    for (const row of FIXTURES.filter((f) => f.status !== "needs-permission" && f.status !== "needs-question" && f.status !== "done-unseen")) expect(pulses(row), row.id).toBe(false);
  });
});

describe("SessionRow (unknown values are not shown)", () => {
  const unknown = FIXTURES.find((f) => f.id === "unknown")!;
  const expanded = (row: typeof unknown) => renderToStaticMarkup(<SessionRow row={row} density="expanded" />);
  it("shows no dash for a model, effort or subagent count that is not known", () => {
    const h = expanded(unknown);
    expect(h).not.toContain(">–<");
    expect(h).not.toContain("subagents");
  });
  it("shows no details line at all when nothing about the session is known", () => {
    expect(expanded({ ...unknown, mode: undefined })).not.toContain("session-row__meta");
  });
  it("still shows what is known, with nothing in place of the rest", () => {
    const h = expanded({ ...unknown, model: "Opus 5.5", subagents: 2 });
    expect(h).toContain("Opus 5.5");
    expect(h).toContain("2 subagents");
    expect(h).not.toContain(">–<");
  });
});

describe("SessionRow (subagent count)", () => {
  const row = { ...FIXTURES.find((f) => f.id === "needs-permission")!, model: "Opus 5.5", phrase: "Thinking", muted: false };
  const text = (h: string) => h.replace(/<[^>]+>/g, "");
  const phraseLine = (h: string) => text(h.slice(h.indexOf("session-row__phrase"), h.indexOf("</div>", h.indexOf("session-row__phrase"))));
  // docs/PLAN.md "Sidebar rows": the second line reads like "Editing src/auth.ts · 2 subagents".
  it("follows the phrase on the second line of a comfortable row", () => {
    const h = renderToStaticMarkup(<SessionRow row={{ ...row, subagents: 2 }} density="comfortable" />);
    expect(phraseLine(h)).toContain("Opus 5.5 · Thinking · 2 subagents");
  });
  it("says one subagent in the singular", () => {
    const h = renderToStaticMarkup(<SessionRow row={{ ...row, subagents: 1 }} density="comfortable" />);
    expect(text(h)).toContain("1 subagent");
    expect(text(h)).not.toContain("1 subagents");
  });
  it("shows once in an expanded row, on its meta line", () => {
    const h = renderToStaticMarkup(<SessionRow row={{ ...row, subagents: 2 }} density="expanded" />);
    expect(text(h).split("2 subagents").length - 1).toBe(1);
    expect(phraseLine(h)).not.toContain("subagents");
  });
});

describe("SessionRow (words stay separate for assistive technology)", () => {
  const row = FIXTURES.find((f) => f.id === "needs-permission")!;
  const h = renderToStaticMarkup(<SessionRow row={{ ...row, model: "Opus 5.5", effort: "high", subagents: 2, recap: { text: "Fixed it", ageMs: 60_000 }, usage: { inContext: 1000, window: 2000, tokensIn: 5, tokensOut: 6, costUsd: 0.1 } }} density="expanded" />);
  it("puts a space between the text spans of the first line, the phrase line and the details, so they are not read as one run", () => {
    expect(h).toMatch(/session-row__name"[^>]*>[^<]*<\/span> <span class="session-row__project"/);
    expect(h).toMatch(/session-row__model">[^<]*<\/span> <span class="session-row__sep">/);
    expect(h).toMatch(/<\/span> <span class="session-row__status-text">/);
    expect(h).toMatch(/<span>Opus 5\.5<\/span> <span>high<\/span> <span>2 subagents<\/span>/);
    expect(h).toMatch(/<\/div> <p class="session-row__recap">/);
    expect(h).toMatch(/<\/p> <div class="session-row__usage">/);
    expect(h).toMatch(/<\/div> <div class="session-row__details"/);
  });
  it("does not split a branch name in two", () => {
    expect(h).toMatch(/session-row__branch-head"[^>]*>[^<]*<\/span><span class="session-row__branch-tail"/);
  });
});

describe("SessionRow: a task", () => {
  const base = FIXTURES.find((f) => f.id === "working")!;
  const task = { ...base, task: true };
  it("shows a Task tag after the project name, as text, with the branch in the title and the accessible name", () => {
    const html = renderToStaticMarkup(<SessionRow row={task} density="comfortable" />);
    expect(html).toMatch(/session-row__project"[^>]*>my-app<\/span> <span class="session-row__task"[^>]*>Task<\/span>/);
    expect(html).toMatch(/title="[^"]*feat\/auth-flow/);
    expect(html).toMatch(/aria-label="[^"]*my-app Task · feat\/auth-flow/);
  });
  it("has a Review changes button, reachable by keyboard with the row's tab stop", () => {
    const onRow = renderToStaticMarkup(<SessionRow row={task} density="comfortable" tabStop onReview={() => {}} />);
    expect(onRow).toMatch(/<button[^>]*class="session-row__review"[^>]*tabindex="0"[^>]*>Review changes<\/button>/);
    const off = renderToStaticMarkup(<SessionRow row={task} density="comfortable" onReview={() => {}} />);
    expect(off).toMatch(/<button[^>]*tabindex="-1"[^>]*>Review changes<\/button>/);
  });
  it("shows neither the tag nor the button on a row that is not a task, or where nothing can open a review", () => {
    const plain = renderToStaticMarkup(<SessionRow row={base} density="comfortable" onReview={() => {}} />);
    expect(plain).not.toContain("session-row__task");
    expect(plain).not.toContain("Review changes");
    expect(renderToStaticMarkup(<SessionRow row={task} density="comfortable" />)).not.toContain("Review changes");
  });
  it("marks a row that has the button, so its text under line 1 keeps clear of it (open when selected)", () => {
    expect(renderToStaticMarkup(<SessionRow row={task} density="comfortable" onReview={() => {}} />)).toMatch(/data-review=""/);
    expect(renderToStaticMarkup(<SessionRow row={task} density="comfortable" selected onReview={() => {}} />)).toMatch(/data-review="open"/);
    expect(renderToStaticMarkup(<SessionRow row={task} density="comfortable" />)).not.toContain("data-review");
    expect(renderToStaticMarkup(<SessionRow row={base} density="comfortable" onReview={() => {}} />)).not.toContain("data-review");
  });
  it("leaves the button out while the name is being edited", () => {
    expect(renderToStaticMarkup(<SessionRow row={task} density="comfortable" tabStop onReview={() => {}} rename={{ onCommit: () => {}, onCancel: () => {} }} />)).not.toContain("Review changes");
  });
  describe("the set up button", () => {
    const limited = { ...base, agent: "claude" as const, status: "limited" as const, phrase: "Status limited", setupLink: true };
    it("is a button named for the row whose visible text is set up, reachable by Tab with the row's tab stop", () => {
      const on = renderToStaticMarkup(<SessionRow row={limited} density="comfortable" tabStop onSetup={() => {}} />);
      expect(on).toMatch(/<button[^>]*class="session-row__setup"[^>]*aria-label="Set up status for [^"]+"[^>]*tabindex="0"[^>]*>set up<\/button>/);
      const off = renderToStaticMarkup(<SessionRow row={limited} density="comfortable" onSetup={() => {}} />);
      expect(off).toMatch(/<button[^>]*session-row__setup[^>]*tabindex="-1"/);
    });
    it("is not rendered without onSetup, on a row with no link, or while renaming", () => {
      expect(renderToStaticMarkup(<SessionRow row={limited} density="comfortable" />)).not.toContain("session-row__setup");
      expect(renderToStaticMarkup(<SessionRow row={base} density="comfortable" onSetup={() => {}} />)).not.toContain("session-row__setup");
      expect(renderToStaticMarkup(<SessionRow row={limited} density="comfortable" onSetup={() => {}} rename={{ onCommit: () => {}, onCancel: () => {} }} />)).not.toContain("session-row__setup");
    });
  });
});

describe("SessionRow: the setup note", () => {
  const row = { ...FIXTURES[0]!, setupNote: { text: "Setup failed (exit 1).", tabId: "t-s" } };
  it("shows the note text and no button: the output opens from the row menu", () => {
    const html = renderToStaticMarkup(<SessionRow row={row} density="comfortable" tabStop />);
    expect(html).toContain("Setup failed (exit 1).");
    expect(html).not.toContain("Open its output");
    expect(html).not.toContain("session-row__setup-output");
    expect(html).not.toContain("data-setup-output");
  });
  it("shows nothing for a row with no note", () => {
    const html = renderToStaticMarkup(<SessionRow row={FIXTURES[0]!} density="comfortable" />);
    expect(html).not.toContain("Setup ");
    expect(html).not.toContain("Open its output");
  });
});

describe("SessionRow and Peek", () => {
  // SessionRow holds no hooks, so calling it gives the element it draws, handlers and all.
  const drawn = (peek: unknown) => SessionRow({ row: FIXTURES[0]!, density: "comfortable", peek } as Parameters<typeof SessionRow>[0]) as { props: Record<string, any> };
  it("hover_opens_nothing: a pointer over or off the row is not handled, whatever the row is given", () => {
    const calls: string[] = [];
    const el = drawn({ onOpen: () => calls.push("open"), onHover: () => calls.push("hover"), onLeave: () => calls.push("leave") });
    expect(el.props.onPointerEnter).toBeUndefined();
    expect(el.props.onPointerLeave).toBeUndefined();
    expect(calls).toEqual([]);
  });
  it("Space on the focused row still opens it", () => {
    let opened = 0;
    const el = drawn({ onOpen: () => opened++ });
    const target = {};
    el.props.onKeyDown({ key: " ", target, currentTarget: target, preventDefault() {} });
    expect(opened).toBe(1);
  });
  it("Space on a row with no Peek is still kept from scrolling the list, and opens nothing", () => {
    // An ended row has no peek; the sidebar list scrolls on a bare Space unless its default is prevented.
    const el = SessionRow({ row: FIXTURES[0]!, density: "comfortable", onSelect() {} } as Parameters<typeof SessionRow>[0]) as { props: Record<string, any> };
    const target = {};
    let prevented = 0;
    el.props.onKeyDown({ key: " ", target, currentTarget: target, preventDefault: () => prevented++, stopPropagation() {} });
    expect(prevented).toBe(1);
  });
});

describe("SessionRow: a recognised harness has no status", () => {
  const recognised: RowModel = { id: "r1", name: "api", project: "my-app", projectKey: "C:\\dev\\my-app", agent: "grok", status: "none", phrase: "" };
  it("draws its mark and name and no glyph, and its accessible name says no status", () => {
    for (const density of ["comfortable", "expanded"] as const) {
      const html = renderToStaticMarkup(<SessionRow row={recognised} density={density} />);
      expect(html, density).toContain('data-agent="grok"');
      expect(html, density).not.toContain("status-glyph");
      expect(html, density).toContain('aria-label="api, my-app. Grok."');
    }
  });
  it("never works its mark, so Aider and Crush never run the generic mark's loop meant for the person's own agents", () => {
    for (const agent of ["grok", "aider", "crush"]) {
      const html = renderToStaticMarkup(<SessionRow row={{ ...recognised, agent: agent === "grok" ? "grok" : "generic", agentName: agent }} density="comfortable" />);
      expect(html, agent).not.toContain("data-working");
    }
  });
});

describe("SessionRow: an idle tab draws no status glyph (#495, ruled 2026-12-11)", () => {
  const agent: RowModel = { id: "i1", name: "api", project: "my-app", projectKey: "C:\\dev\\my-app", agent: "claude", status: "idle", phrase: "Idle", contextPct: 42 };
  it("keeps its context ring and its second line, and its accessible name still says Idle", () => {
    for (const density of ["comfortable", "expanded"] as const) {
      const html = renderToStaticMarkup(<SessionRow row={agent} density={density} />);
      expect(html, density).not.toContain("status-glyph");
      expect(html, density).toContain("context-ring");
      expect(html, density).toContain('role="img" aria-label="Context 42% used"');
      expect(html, density).toContain('<span class="session-row__status-text">Idle</span>');
      expect(html, density).toContain("Claude, Idle.");
    }
  });
  it("leaves a failed shell command's words on the second line, with no glyph", () => {
    const shell: RowModel = { ...agent, id: "i2", agent: "powershell", phrase: "Last command failed (exit 2)" };
    delete (shell as { contextPct?: number }).contextPct;
    const html = renderToStaticMarkup(<SessionRow row={shell} density="comfortable" />);
    expect(html).not.toContain("status-glyph");
    expect(html).toContain("Last command failed (exit 2)");
  });
  it("still draws every other status's glyph", () => {
    // A waiting row draws none (#801): its fill says it.
    for (const row of FIXTURES.filter((f) => f.status !== "idle" && f.status !== "working" && f.status !== "none" && f.status !== "needs-permission" && f.status !== "needs-question"))
      expect(renderToStaticMarkup(<SessionRow row={row} density="comfortable" />), row.id).toContain('class="status-glyph"');
  });
});
