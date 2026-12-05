import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./SelectedMark.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const sessionRowCss = readFileSync(new URL("../../features/sidebar/SessionRow.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");
const sessionRowTsx = readFileSync(new URL("../../features/sidebar/SessionRow.tsx", import.meta.url), "utf8");

const SELECTORS = ['[aria-selected="true"]', '[aria-current="true"]', '[data-selected="true"]'];
const outsideForced = css.slice(0, css.indexOf("@media (forced-colors: active)"));
const forced = css.slice(css.indexOf("@media (forced-colors: active)"));

// #313 (2026-12-05): the coloured end bar belongs to the sidebar's selected terminal alone; every other selected item has the fill, a
// neutral cue and the forced-colours outline.
describe("SelectedMark: a selected item has cues that do not depend on each other", () => {
  it("fills the item (colour-independent of the others)", () => {
    expect(css).toMatch(/\.is-selected-mark\[aria-selected="true"\][\s\S]*?box-shadow:\s*inset 0 0 0 100vmax var\(--selected\)/);
  });
  it("draws no coloured bar by default: no pseudo-element, no accent", () => {
    expect(css).not.toContain("::before");
    expect(css).not.toContain("::after");
    expect(css).not.toContain("var(--accent)");
  });
  it("sets the selected item's text in the strong foreground, a cue that moves nothing", () => {
    const start = outsideForced.indexOf(`.is-selected-mark${SELECTORS[0]}`);
    const block = outsideForced.slice(start, outsideForced.indexOf("}", start));
    for (const a of SELECTORS) expect(block, a).toContain(`.is-selected-mark${a}`);
    expect(block).toMatch(/(^|[\s;{])color:\s*var\(--text-1\)/);
  });
  it("shifts no layout when an item becomes selected: no weight, size, spacing, border or padding change", () => {
    expect(css).not.toMatch(/font-(weight|size|stretch)|letter-spacing|padding|margin|border|inline-size|block-size/);
  });
  it("covers aria-selected, aria-current and data-selected", () => {
    for (const a of SELECTORS) expect(css, a).toContain(a);
  });
  it("keeps a Highlight outline in forced colours, where fills and shadows are dropped", () => {
    for (const a of SELECTORS) expect(forced, a).toContain(`.is-selected-mark${a}`);
    expect(forced).toMatch(/outline:\s*2px solid Highlight/);
    expect(forced).not.toMatch(/border[a-z-]*color/);
  });
  it("uses logical properties only", () => {
    expect(css).not.toMatch(/\b(left|right|top|bottom)\s*:/);
  });
});

describe("the sidebar's selected terminal keeps its coloured bar", () => {
  it("draws the bar from the row's own element, in the accent, outside SelectedMark", () => {
    expect(sessionRowTsx).toContain('className="session-row__bar"');
    expect(sessionRowCss).toMatch(/\.session-row__bar \{[^}]*background:\s*var\(--accent\)/);
  });
  it("does not take the shared mark, so the shared mark's change leaves the row's cues as they were", () => {
    expect(sessionRowTsx).not.toContain("selectedProps");
    expect(sessionRowTsx).not.toContain("is-selected-mark");
  });
});
