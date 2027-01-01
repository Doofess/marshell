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

// #801: a waiting tab's item pulses as its row does.
describe("Rail.css a waiting item's pulse (#801)", () => {
  const css = read("./Rail.css");
  const motion = read("../../styles/motion.css").replace(/\/\*[\s\S]*?\*\//g, "");
  const fc = css.slice(css.indexOf("@media (forced-colors: active)"));

  it("is filled with one colour of its own, steady at the row's 12%, which the row's pulse moves", () => {
    expect(rule(css, ".rail__item")).toMatch(/--signal-tint:\s*color-mix\(in oklch, var\(--signal\) 12%, transparent\)/);
    expect(rule(css, ".rail__item")).toMatch(/--pulse-low:\s*color-mix\(in srgb, var\(--signal\) var\(--pulse-faint\), var\(--bg-frame\)\)/);
    expect(rule(css, ".rail__item")).toMatch(/--pulse-high:\s*color-mix\(in srgb, var\(--signal\) 12%, var\(--bg-frame\)\)/);
    expect(rule(css, ".rail__item[data-calls]")).toMatch(/--wait-fill:\s*var\(--signal-tint\)/);
    expect(rule(css, ".rail__item[data-calls]")).toMatch(/background-color:\s*var\(--wait-fill\)/);
    // The pulse itself is the row's (SessionRow.css.test.ts): one rule names both.
    expect(motion).toMatch(/:is\(\.session-row, \.rail__item\)\[data-pulse\] \{\s*animation: wait-pulse/);
    // Its registration is beside the keyframes, which the sidebar's rows need with the rail folded away or not.
    expect(css).not.toContain("@property --wait-fill");
  });
  it("hands the fill on to the unread dot alone, whose gap reads it", () => {
    expect(rule(css, ".rail__dot")).toMatch(/--wait-fill:\s*inherit;/);
    expect(rule(css, ".rail__mark")).toMatch(/--wait-fill:\s*inherit;/);
  });
  it("keeps the hover wash on top of the pulsing fill", () => {
    expect(rule(css, ".rail__item:hover")).toMatch(/--hover-wash:\s*linear-gradient\(var\(--hover\), var\(--hover\)\)/);
  });
  it("keeps its colour under the pointer, with the hover fill over it", () => {
    expect(rule(css, ".rail__item[data-calls]:hover")).toMatch(/background:\s*linear-gradient\(var\(--hover\), var\(--hover\)\) var\(--wait-fill\)/);
    expect(css.indexOf(".rail__item[data-calls]:hover")).toBeGreaterThan(css.indexOf(".rail__item:hover {"));
  });
  it("draws a steady bar in a system colour at the item's start in forced colors", () => {
    const bar = rule(fc, ".rail__item[data-calls] .rail__stripe");
    expect(bar).toMatch(/border-inline-start:\s*6px solid CanvasText/);
    expect(bar).not.toContain("background");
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
    // Four layers, the top one first: the selected fill, the hover fill, a waiting item's colour (#801), then the rail's
    // surface. A state turns its own layer on.
    expect(rule(css, ".rail__dot")).toMatch(
      /box-shadow:\s*0 0 0 [\d.]+px var\(--gap-selected\),\s*0 0 0 [\d.]+px var\(--gap-hover\),\s*0 0 0 [\d.]+px var\(--wait-fill\),\s*0 0 0 [\d.]+px var\(--rail-gap\)/,
    );
    const item = rule(css, ".rail__item");
    expect(item).toContain(`--rail-gap: ${surface}`);
    expect(item).toMatch(/--gap-selected:\s*transparent/);
    expect(item).toMatch(/--gap-hover:\s*transparent/);
  });
  it("wears the item's own fill in the gap, by the same token, so no appearance shows a ring", () => {
    // High contrast raises --selected and --hover to 20% (appearance.css); a gap with its own copy of 7% and 4% would show as a ring.
    const fill = (sel: string, prop: string) => new RegExp(`${prop}:[^;]*var\\((--selected|--hover)\\)`).exec(rule(css, sel))?.[1];
    for (const sel of ['.rail__item[aria-current="true"]', ".rail__item[data-visible]", ".rail__item:active"]) {
      expect(rule(css, sel), sel).toMatch(/--gap-selected:\s*var\(--selected\)/);
      expect(fill(sel, "box-shadow"), sel).toBe("--selected");
    }
    expect(rule(css, ".rail__item:hover")).toMatch(/--gap-hover:\s*var\(--hover\)/);
    expect(fill(".rail__item:hover", "background")).toBe("--hover");
    expect(css).not.toMatch(/--rail-gap:\s*color-mix/);
    expect(css).not.toMatch(/--gap-(selected|hover):[^;]*\d%/);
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

// Owner ruling 2026-12-05 (#330 review): the collapsed rail's selected terminal has the coloured bar. #425 took the bar off the sidebar's
// rows and does not name the rail, so the rail keeps it.
describe("Rail.css selected terminal bar", () => {
  const css = read("./Rail.css");
  const bar = rule(css, '.rail__item[aria-current="true"]::after');
  it("is a short accent pill on the inline end", () => {
    expect(bar).toMatch(/background:\s*var\(--accent\)/);
    expect(bar).toMatch(/inset-inline-end:\s*var\(--space-1\)/);
    for (const decl of ["inline-size: 3px", "block-size: 16px", "border-radius: 1.5px"]) expect(bar, decl).toContain(decl);
  });
  it("keeps a system-colour bar in forced colors, beside the Highlight outline", () => {
    const fc = css.slice(css.indexOf("@media (forced-colors: active)"));
    const i = fc.indexOf('.rail__item[aria-current="true"]::after {');
    expect(i).toBeGreaterThan(-1);
    const r = fc.slice(i, fc.indexOf("}", i));
    expect(r).toContain("forced-color-adjust: none");
    expect(r).toMatch(/background:\s*Highlight/);
  });
});
