import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const raw = readFileSync(new URL("./SelectedMarkIcon.css", import.meta.url), "utf8");
const css = raw.replace(/\/\*[\s\S]*?\*\//g, "");
const at = css.indexOf("@media (forced-colors: active)");
const outsideForced = css.slice(0, at);
const forced = css.slice(at);
const SELECTORS = ['[aria-selected="true"]', '[aria-current="true"]', '[data-selected="true"]'];

// Owner ruling 2026-12-05 (#330 review): an icon-only item has no text for the strong foreground to colour, so its selection takes a
// neutral bar beside the fill: in the text colour, never the accent (the accent bar is the sidebar terminal's and the collapsed rail's).
describe("SelectedMarkIcon: an icon-only selected item", () => {
  it("draws a bar on each selected state, from a pseudo-element, so it moves no layout", () => {
    for (const a of SELECTORS) expect(outsideForced, a).toContain(`.is-selected-mark--icon${a}::after`);
    expect(outsideForced).toMatch(/position:\s*absolute/);
  });
  it("paints the bar in the text colour, never the accent", () => {
    expect(outsideForced).toMatch(/background:\s*var\(--text-1\)/);
    expect(css).not.toContain("var(--accent)");
  });
  it("keeps the bar and its outline visible in forced colours, in system colours only", () => {
    expect(forced).toMatch(/forced-color-adjust:\s*none/);
    expect(forced).toMatch(/background:\s*CanvasText/);
    expect(forced).not.toMatch(/#[0-9a-f]{3,8}\b|var\(--/i);
  });
  it("uses logical properties only", () => {
    expect(css).not.toMatch(/\b(left|right|top|bottom|width|height)\s*:/);
  });
});
