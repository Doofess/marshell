import { readFileSync } from "node:fs";
import { describe, expect, it } from "vitest";

const read = (f: string) => readFileSync(new URL(f, import.meta.url), "utf8");
const rule = (css: string, s: string) => {
  const i = css.indexOf(`${s} {`);
  return i < 0 ? "" : css.slice(i, css.indexOf("}", i));
};
const HOVER = "@media (hover: hover) and (pointer: fine) {";

describe.each([
  ["Sidebar.css", ".sidebar__menu"],
  ["Rail.css", ".rail__menu"],
])("%s menu button", (file, sel) => {
  const css = read(`./${file}`);
  it("keeps the focus ring and has no outline: none", () => {
    expect(rule(css, sel)).not.toMatch(/outline:\s*none/);
    expect(rule(css, `${sel}:focus-visible`)).toMatch(/outline:\s*2px solid/);
  });
  it("fills on press, and on hover only where hover exists", () => {
    expect(rule(css, `${sel}:active`)).toContain("background");
    const at = css.indexOf(HOVER, css.indexOf(sel));
    expect(at).toBeGreaterThan(-1);
    const block = css.slice(at, css.indexOf("\n}\n", at));
    expect(block).toContain(`${sel}:hover`);
    const hovers = css.split(`${sel}:hover`).length - 1;
    expect(hovers).toBe(1);
  });
  it("draws its icon in ButtonText in forced colors", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const i = fc.indexOf(sel);
    expect(i).toBeGreaterThan(-1);
    expect(fc.slice(i, fc.indexOf("}", i))).toMatch(/color:\s*ButtonText/);
  });
});

describe("Rail.css unread dot", () => {
  const css = read("./Rail.css");
  it("is a small round dot pinned to the mark's corner, in a logical inset", () => {
    const r = rule(css, ".rail__dot");
    expect(r).toMatch(/position:\s*absolute/);
    expect(r).toMatch(/border-radius:\s*50%/);
    expect(r).toMatch(/inset-inline-end:/);
    expect(r).not.toMatch(/(^|[\s;{])(left|right)\s*:/m);
  });
  it("sits in a cut-out gap of the rail's own surface, so it never touches a vendor mark's colour", () => {
    const surface = /background:\s*(var\(--[\w-]+\))/.exec(rule(css, ".rail"))?.[1];
    expect(surface).toBeDefined();
    expect(rule(css, ".rail__dot")).toMatch(/box-shadow:\s*0 0 0 [\d.]+px var\(--rail-gap\)/);
    // The gap is the rail's surface; under a hover or selected fill (translucent text colour) it carries that fill too, so no ring shows.
    expect(rule(css, ".rail__item")).toContain(`--rail-gap: ${surface}`);
    const gap = (sel: string) => /--rail-gap:\s*([^;]+);/.exec(rule(css, sel))?.[1];
    for (const sel of ['.rail__item[aria-current="true"]', ".rail__item[data-visible]", ".rail__item:active"]) expect(gap(sel), sel).toBe(`color-mix(in oklch, var(--text-1) 7%, ${surface})`);
    expect(gap(".rail__item:hover")).toBe(`color-mix(in oklch, var(--text-1) 4%, ${surface})`);
  });
  it("takes the gap in Canvas in forced colors, where the rail's surface is Canvas", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const i = fc.indexOf(".rail__dot {");
    expect(fc.slice(i, fc.indexOf("}", i))).toMatch(/box-shadow:\s*0 0 0 [\d.]+px Canvas/);
  });
  it("stays visible in forced colors, painted in a system colour", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const i = fc.indexOf(".rail__dot {");
    expect(i).toBeGreaterThan(-1);
    const r = fc.slice(i, fc.indexOf("}", i));
    expect(r).toContain("forced-color-adjust: none");
    expect(r).toMatch(/background:\s*CanvasText/);
  });
});
