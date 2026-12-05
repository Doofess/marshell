import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const css = readFileSync(new URL("./Doctor.css", import.meta.url), "utf8").replace(/\/\*[\s\S]*?\*\//g, "");

describe("Doctor.css", () => {
  it("draws no box: the only borders are radius and a start-edge bar", () => {
    for (const m of css.matchAll(/border[a-z-]*\s*:[^;]+;/g)) expect(m[0], m[0]).toMatch(/border-radius|border-inline-start/);
  });
  it("tells the group by a fill and a start-edge bar, and again with an outline in forced colours", () => {
    expect(css).toMatch(/\.doctor__row\s*\{[^}]*background:\s*var\(--fill\)/);
    expect(css).toMatch(/\.doctor__row\[data-group="broken"\]\s*\{[^}]*border-inline-start/);
    const forced = css.slice(css.indexOf("@media (forced-colors: active)"));
    expect(forced).toMatch(/\.doctor__row/);
  });
  it("shows a fixed row with a tick in words (the Fixed label), not by colour alone", () => {
    expect(css).toMatch(/\.doctor__row\[data-state="fixed"\]/);
  });
  it("floats the toast on a pill shadow, enters it only with motion allowed and fades in 80 ms for reduced motion", () => {
    expect(css).toMatch(/\.toast\s*\{[^}]*box-shadow:\s*var\(--shadow-pill\)/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: no-preference\)[\s\S]*?\.toast/);
    expect(css).toMatch(/@media \(prefers-reduced-motion: reduce\)[\s\S]*?80ms/);
  });
  it("scrolls nothing except the fix sheet's body (the page body does the rest; see dialogBodies.test.ts)", () => {
    expect([...css.matchAll(/overflow(-x|-y)?:\s*(auto|scroll)/g)]).toHaveLength(1);
    expect(css).toMatch(/\.fix-sheet__body\s*\{[^}]*overflow-y:\s*auto/);
  });
  it("keeps the files disclosure's own marker, rings its summary on focus and names it in forced colours", () => {
    expect(css).toMatch(/\.doctor__loads summary:focus-visible[^{]*\{[^}]*outline:\s*2px/);
    for (const m of css.matchAll(/\.doctor__loads summary[^{]*\{([^}]*)\}/g)) expect(m[1], m[0]).not.toMatch(/list-style|display/);
    expect(css).toMatch(/\.doctor__loads summary\s*\{[^}]*min-block-size:\s*24px/);
    const forced = css.slice(css.indexOf("@media (forced-colors: active)"));
    expect(forced).toMatch(/\.doctor__loads summary\s*\{[^}]*color:\s*CanvasText/);
    expect(forced).toMatch(/\.doctor__loads summary:focus-visible\s*\{[^}]*outline:\s*2px solid Highlight/);
  });
  // Review of #309: the read-only buttons during a check looked enabled in High Contrast, where --text-2 is replaced.
  it("greys a button that is off in forced colours, with the system's GrayText", () => {
    const forced = css.slice(css.indexOf("@media (forced-colors: active)"));
    for (const selector of ['.doctor__btn[aria-disabled="true"]', ".doctor__btn:disabled"]) {
      const rule = [...forced.matchAll(/([^{}]+)\{([^{}]*)\}/g)].find((r) => r[1]!.split(",").some((s) => s.trim() === selector));
      expect(rule?.[2], selector).toMatch(/color:\s*GrayText\s*;/);
      expect(rule?.[2], selector).toMatch(/outline-color:\s*GrayText\s*;/);
    }
  });
  it("rings the status line the focus moves to after a check, in forced colours with Highlight", () => {
    for (const target of [".doctor__summary:focus-visible", ".doctor__status:focus-visible"]) {
      const rules = [...css.matchAll(/([^{}]+)\{([^{}]*)\}/g)].filter((r) => r[1]!.split(",").some((s) => s.trim() === target));
      expect(rules.some((r) => /outline:\s*2px solid var\(--focus/.test(r[2]!)), target).toBe(true);
      expect(rules.some((r) => /outline:\s*2px solid Highlight/.test(r[2]!)), target).toBe(true);
    }
  });
  it("mutes a file that loads later or not at all, and indents an import by its depth", () => {
    expect(css).toMatch(/\.doctor__load-files li\[data-when="whenUsed"\],\s*\.doctor__load-files li\[data-when="notLoaded"\]\s*\{[^}]*color:\s*var\(--text-2\)/);
    expect(css).toMatch(/\.doctor__load-files li\s*\{[^}]*padding-inline-start:\s*calc\(var\(--depth\) \* 1\.25em\)/);
  });
});
