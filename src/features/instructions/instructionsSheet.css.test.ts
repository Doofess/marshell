import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./instructionsSheet.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("instructionsSheet.css", () => {
  // Found in the 7a live check: with an `auto` row the row grew to a long diff, the sheet's `max-block-size: 100%`
  // had nothing to resolve against, and the sheet's buttons ended up below the window.
  it("sizes the sheet's row to the overlay, so a long change keeps its buttons in the window", () => {
    expect(css).toMatch(/\.instructions-sheet-overlay\s*\{[^}]*grid-template-rows:\s*minmax\(0,\s*1fr\)/);
  });
  it("draws no box: the only borders are radius and a start-edge bar", () => {
    for (const m of css.matchAll(/border[a-z-]*\s*:[^;]+;/g)) expect(m[0], m[0]).toMatch(/border-radius|border-inline-start/);
  });
  it("scrolls nothing except the sheet's body (see dialogBodies.test.ts)", () => {
    expect([...css.matchAll(/overflow(-x|-y)?:\s*(auto|scroll)/g)]).toHaveLength(1);
    expect(css).toMatch(/\.instructions-sheet__body\s*\{[^}]*overflow-y:\s*auto/);
  });
});
