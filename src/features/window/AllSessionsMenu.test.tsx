import { readFileSync } from "node:fs";
import { renderToStaticMarkup } from "react-dom/server";
import { describe, expect, it } from "vitest";
import { FIXTURES } from "../sidebar/fixtures";
import { terminalLabel } from "../sidebar/labels";
import { AllSessionsMenu } from "./AllSessionsMenu";

const twenty = Array.from({ length: 20 }, (_, i) => ({ ...FIXTURES[i % 5]!, id: `s${i}`, name: `session-${i + 1}` }));
const html = (p: Partial<Parameters<typeof AllSessionsMenu>[0]> = {}) => renderToStaticMarkup(<AllSessionsMenu rows={twenty} {...p} />);
const css = readFileSync(new URL("./AllSessionsMenu.css", import.meta.url), "utf8");

describe("AllSessionsMenu", () => {
  it("is a named dialog with every session in it, however many there are", () => {
    const h = html();
    expect(h).toContain('role="dialog"');
    expect(h).toContain('aria-label="All terminals"');
    expect((h.match(/class="all-sessions__row[ "]/g) ?? []).length).toBe(20);
  });
  it("marks a muted terminal's glyph, so its check does not play its draw here either", () => {
    const glyphs = (rows: typeof twenty) => [...html({ rows }).matchAll(/<svg class="status-glyph"[^>]*>/g)].map((m) => m[0]);
    for (const g of glyphs(twenty.map((r) => ({ ...r, muted: true })))) expect(g).toContain("data-muted");
    for (const g of glyphs(twenty.map((r) => ({ ...r, muted: false })))) expect(g).not.toContain("data-muted");
  });
  it("marks the glyph of a terminal the person marked unread, so its check does not redraw here either", () => {
    const glyphs = (rows: typeof twenty) => [...html({ rows }).matchAll(/<svg class="status-glyph"[^>]*>/g)].map((m) => m[0]);
    for (const g of glyphs(twenty.map((r) => ({ ...r, marked: true })))) expect(g).toContain("data-marked");
    for (const g of glyphs(twenty)) expect(g).not.toContain("data-marked");
  });
  it("draws no question mark and says no question for a command's end (#801)", () => {
    const h = html({ rows: [{ ...FIXTURES[0]!, status: "needs-question", phrase: "Command Finished", agent: "powershell", commandEnded: true }] });
    expect(h).toContain('data-kind="done-seen"');
    expect(h).not.toMatch(/question/i);
    expect(h).toMatch(/aria-label="[^"]*Command finished\. PowerShell, Needs you\."/);
  });
  it("takes its own title, and counts what it holds", () => {
    const h = html({ title: "Needs you" });
    expect(h).toContain('aria-label="Needs you"');
    expect(h).toContain("20 terminals");
  });
  it("shows each session's status glyph, name, project and phrase, and names the button with its visible text first", () => {
    const h = html();
    expect(h).toContain("status-glyph");
    expect(h).toContain("session-1");
    expect(h).toContain(`aria-label="${terminalLabel(twenty[0]!)}, `);
    expect(h).not.toContain("session-number");
  });
  it("shows the phrase in Title Case and speaks it in sentence case inside the button's name", () => {
    const row = { id: "r1", name: "api", project: "my-app", projectKey: "my-app", agent: "claude", status: "needs-permission", phrase: "Wants to Run Bash" } as const;
    const h = html({ rows: [row] });
    expect(h).toContain("Wants to Run Bash</span>");
    expect(h).toContain(`aria-label="${terminalLabel(row)}, Wants to run Bash.`);
  });
  it("marks the selected session", () => {
    expect(html({ selectedId: "s3" })).toContain('aria-current="true"');
    expect(html()).not.toContain("aria-current");
  });
  it("carries the vendor on each row so the focus ring and tint follow it", () => {
    expect(html()).toContain('data-agent="claude"');
  });
  it("is the one place in the main window's shell where a list may scroll, with the themed scrollbar visible", () => {
    expect(html()).toContain("scroll-menu");
    expect(css).toMatch(/\.scroll-menu\s*\{[^}]*overflow-y:\s*auto/);
    expect(css).toMatch(/max-block-size/);
    expect(css).not.toMatch(/scrollbar-width:\s*none|::-webkit-scrollbar\s*\{\s*display:\s*none/);
  });
  it("uses fills, tokens and logical properties only", () => {
    expect(css).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(/i);
    expect(css).not.toMatch(/\b(margin|padding|border)-(left|right|top|bottom)\b/);
    expect(css).toContain(".all-sessions__row:focus-visible");
    expect(css).toContain(".all-sessions__row:active");
    expect(css).not.toMatch(/outline:\s*none/);
  });
  it("puts no literal colour in the markup", () => {
    expect(html()).not.toMatch(/#[0-9a-f]{3,8}\b|rgb\(|oklch\(/i);
  });
});

describe("AllSessionsMenu: names and text agree", () => {
  it("puts a space between the project, name and phrase, so the visible text is contained in the accessible name", () => {
    const h = renderToStaticMarkup(<AllSessionsMenu rows={FIXTURES.slice(0, 3)} />);
    expect(h).toMatch(/<\/span> <span class="all-sessions__name"/);
    expect(h).toMatch(/<\/span> <span class="all-sessions__phrase"/);
  });
  it("names an all-terminals item with its place after the label, and draws no place", () => {
    const rows = [{ ...FIXTURES[0]!, id: "p1", name: "pwsh", twin: { index: 2, of: 3 } }];
    const h = renderToStaticMarkup(<AllSessionsMenu rows={rows} />);
    expect(h).toContain(`aria-label="${terminalLabel(rows[0]!)}, 2 of 3, `);
    expect(h.replace(/aria-label="[^"]*"/g, "")).not.toContain("2 of 3");
  });
});

describe("AllSessionsMenu: a recognised harness has no status", () => {
  it("draws no glyph for it and names its mark with no status", () => {
    const row = { id: "r1", name: "api", project: "my-app", projectKey: "my-app", agent: "grok", status: "none", phrase: "" } as const;
    const h = renderToStaticMarkup(<AllSessionsMenu rows={[row]} />);
    expect(h).not.toContain("status-glyph");
    expect(h).toContain('. Grok."');
    expect(h).not.toMatch(/Grok, /);
  });
});

describe("AllSessionsMenu: an idle tab draws no status glyph (#495)", () => {
  it("keeps the glyph's column empty so the names line up, and its name still says Idle", () => {
    const row = { id: "r1", name: "api", project: "my-app", projectKey: "my-app", agent: "claude", status: "idle", phrase: "Idle" } as const;
    const h = renderToStaticMarkup(<AllSessionsMenu rows={[row]} />);
    expect(h).not.toContain("status-glyph");
    expect(h).toContain("all-sessions__no-status");
    expect(h).toContain("Claude, Idle.");
  });
});

describe("AllSessionsMenu: a plain shell's row says nothing about idleness (#539)", () => {
  const shell = { id: "p", name: "pwsh", project: "my-app", projectKey: "my-app", agent: "powershell", status: "idle", phrase: "" } as const;
  it("names a shell at its prompt with no status word", () => {
    const h = renderToStaticMarkup(<AllSessionsMenu rows={[shell]} />);
    expect(h).toContain('. PowerShell."');
    expect(h).not.toContain("Idle");
  });
  it("keeps the second line after a failed command, with no Idle", () => {
    const h = renderToStaticMarkup(<AllSessionsMenu rows={[{ ...shell, phrase: "Last Command Failed (Exit 2)" }]} />);
    expect(h).toContain('Last command failed (exit 2). PowerShell."');
    expect(h).not.toContain("Idle");
  });
});
